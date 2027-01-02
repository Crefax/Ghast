//! Connection setup and the session driver: connect → handshake → login → play loop.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use ghast_auth::connect::{Connector, TargetAddr};
use ghast_auth::offline::OfflineProfile;
use ghast_protocol::{FrameDecoder, FrameEncoder, PacketFilter, RawPacket, State};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{Instant, MissedTickBehavior};

use crate::common::{
    ClientSettings, ConfigInbound, ConfigOutbound, Inbound, KnownPack, LoginInbound, chat_to_plain,
};
use crate::engine::{Behavior, CoreOptions, Engine};
use crate::error::{ClientError, SessionEnd};
use crate::interest::Interests;
use crate::packs::ServerPacks;
use crate::sim::{Sim, SimError};
#[cfg(feature = "v1_8")]
use crate::version::V1_8;
#[cfg(feature = "v1_12_2")]
use crate::version::V1_12_2;
#[cfg(feature = "v1_16_5")]
use crate::version::V1_16_5;
#[cfg(feature = "v26_1")]
use crate::version::V26_1;
#[cfg(feature = "v26_2")]
use crate::version::V26_2;
#[cfg(feature = "v26_3")]
use crate::version::V26_3;
#[cfg(feature = "v26_4")]
use crate::version::V26_4;
use crate::version::{ClientVersion, GameVersion, HasSim};

/// Length of one client tick.
pub const TICK: Duration = Duration::from_millis(50);

/// The account a client logs in with.
#[derive(Clone)]
#[non_exhaustive]
pub enum Account {
    /// Offline mode (the server does not authenticate; the UUID derives from the name).
    Offline(OfflineProfile),
    /// A Microsoft account session (needed for online-mode servers).
    #[cfg(feature = "microsoft")]
    Microsoft {
        /// The logged-in session (access token and profile).
        session: ghast_auth::microsoft::MinecraftSession,
        /// The client that makes the session-server `join` call.
        auth: Arc<ghast_auth::microsoft::MicrosoftAuth>,
    },
}

impl Account {
    /// An offline account (the name is checked like vanilla: 1–16 of `[A-Za-z0-9_]`).
    pub fn offline(name: &str) -> Result<Self, ClientError> {
        Ok(Account::Offline(OfflineProfile::new(name)?))
    }

    /// The player name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Account::Offline(p) => p.name(),
            #[cfg(feature = "microsoft")]
            Account::Microsoft { session, .. } => &session.profile.name,
        }
    }

    /// The profile id (offline: derived from the name like vanilla's offline mode).
    #[must_use]
    pub fn uuid(&self) -> uuid::Uuid {
        match self {
            Account::Offline(p) => p.uuid(),
            #[cfg(feature = "microsoft")]
            Account::Microsoft { session, .. } => session.profile.id,
        }
    }
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Account::Offline(p) => f.debug_tuple("Offline").field(&p.name()).finish(),
            #[cfg(feature = "microsoft")]
            Account::Microsoft { session, .. } => f
                .debug_struct("Microsoft")
                .field("name", &session.profile.name)
                .finish_non_exhaustive(),
        }
    }
}

/// A configured client: where to connect, which version, which account, and how.
///
/// One `Client` can run any number of sessions one after another (reconnects); run several
/// clients concurrently for several bots (one per process, or many tasks in one process —
/// a failing session never affects another).
#[derive(Debug, Clone)]
pub struct Client {
    address: TargetAddr,
    version: GameVersion,
    account: Account,
    connector: Connector,
    settings: ClientSettings,
    brand: Option<String>,
    sensitivity: f32,
    silent_hold: Duration,
    /// [`Client::click_settle_ticks`] (`None`: the inventory's default).
    click_settle_ticks: Option<u32>,
    /// [`Client::silent_budget`] in blocks (`None`: off).
    silent_budget: Option<f64>,
    /// [`Client::correction_history`].
    correction_history: bool,
    read_timeout: Duration,
    login_timeout: Duration,
    record: Option<std::path::PathBuf>,
    force_step_position: crate::sim::ForceStepPosition,
    hold_turn_on_action: bool,
    entity_push: bool,
    turn_rate: (f64, f64),
    gui_releases_keys: bool,
    terrain_screen_keep_alive: bool,
    /// [`Client::max_maps`].
    max_maps: usize,
    world_config: Option<ghast_world::WorldConfig>,
    shared_chunks: Option<ghast_world::SharedChunks>,
    /// Server resource packs ([`crate::packs`]).
    pub(crate) packs: Arc<crate::packs::PackConfig>,
    signed_chat: bool,
    follow_transfers: bool,
    /// 26.4+: properties appended to the first connection's handshake host.
    host_properties: Option<ghast_protocol::login::HostProperties>,
    /// Profile keys for signed chat, shared by this client's sessions (fetched once, then
    /// reused until they are due for a refresh).
    profile_keys: Arc<std::sync::Mutex<Option<Arc<ProfileKeys>>>>,
    /// Plugin channels ([`crate::plugin_channel`]; `None`: vanilla, nothing read or sent).
    pub(crate) plugins: Option<Arc<crate::plugin_channel::Plugins>>,
}

use ghast_auth::chat::ProfileKeys;

impl Client {
    /// A client with vanilla defaults: direct connection (see [`Client::connector`]),
    /// brand `vanilla`, sensitivity 0.5, 30 s read timeout.
    #[must_use]
    pub fn new(address: TargetAddr, version: GameVersion, account: Account) -> Self {
        Client {
            address,
            version,
            account,
            connector: Connector::new(),
            settings: ClientSettings::default(),
            brand: Some("vanilla".to_owned()),
            sensitivity: 0.5,
            silent_hold: Duration::from_millis(1500),
            click_settle_ticks: None,
            silent_budget: None,
            correction_history: false,
            read_timeout: Duration::from_secs(30),
            login_timeout: Duration::from_secs(30),
            record: None,
            force_step_position: crate::sim::ForceStepPosition::Off,
            hold_turn_on_action: true,
            entity_push: true,
            turn_rate: (
                crate::rotation::Rotation::MAX_YAW_PER_TICK,
                crate::rotation::Rotation::MAX_PITCH_PER_TICK,
            ),
            gui_releases_keys: true,
            terrain_screen_keep_alive: true,
            max_maps: crate::maps::MAX_MAPS,
            world_config: None,
            shared_chunks: None,
            packs: Arc::default(),
            signed_chat: true,
            follow_transfers: false,
            host_properties: None,
            profile_keys: Arc::default(),
            plugins: None,
        }
    }

    /// 26.4+: properties the handshake carries after the host (`host?key=value&…`, vanilla
    /// `ServerConnectionDetails`), for example the connection id
    /// ([`ghast_protocol::login::KEY_ID`]) that vanilla takes from an `id@host` address and a
    /// server with `allowed-connection-ids` checks. Keys starting with `_` are reserved for such
    /// uses. Older versions send the plain host. A followed transfer
    /// ([`Client::follow_transfers`]) carries the transfer packet's properties instead, like
    /// vanilla.
    #[must_use]
    pub fn host_properties(mut self, properties: ghast_protocol::login::HostProperties) -> Self {
        self.host_properties = (!properties.is_empty()).then_some(properties);
        self
    }

    /// Signed chat on encrypted (online-mode) connections, 1.19.3+ (default on, like vanilla):
    /// the client gets the account's profile key pair (with the `microsoft` feature from the
    /// Minecraft services, or the one given to [`Client::profile_keys`]), announces a chat
    /// session after each join and signs chat messages and signable command arguments. Off:
    /// everything is sent unsigned (servers with `enforce-secure-profile` then refuse chat).
    /// Offline-mode connections never sign (vanilla has no key pair there).
    #[must_use]
    pub fn signed_chat(mut self, on: bool) -> Self {
        self.signed_chat = on;
        self
    }

    /// Follow server transfers (1.20.5+ `transfer`, default off): the client closes the
    /// connection and logs in to the target with the transfer intent, carrying the cookies the
    /// server stored, within the same [`Client::run`] (the behaviour stops and starts again, as
    /// on a reconnect; at most 8 transfers in a row, where a session that was in play for 30 s
    /// starts a new row). A transfer from a server behind the [`Client::connector`]'s proxy to a
    /// target its policy would reach directly is not followed. Off, the session ends with
    /// [`SessionEnd::Transferred`] and the application decides (vanilla always follows; a
    /// library should not let a server move a bot to any host, through its proxy, unasked).
    #[must_use]
    pub fn follow_transfers(mut self, on: bool) -> Self {
        self.follow_transfers = on;
        self
    }

    /// Uses this profile key pair for signed chat instead of fetching one (for example a pair
    /// kept from an earlier run; it must belong to the account's profile id).
    #[must_use]
    pub fn profile_keys(self, keys: ProfileKeys) -> Self {
        if let Ok(mut k) = self.profile_keys.lock() {
            *k = Some(Arc::new(keys));
        }
        self
    }

    /// How to open the TCP connection (SOCKS5 proxy, proxy policy, timeouts, SRV lookups: the
    /// address is given to [`Connector::connect_server`], and the handshake names where it
    /// went, like the real client).
    #[must_use]
    pub fn connector(mut self, connector: Connector) -> Self {
        self.connector = connector;
        self
    }

    /// Client settings sent after joining.
    #[must_use]
    pub fn settings(mut self, settings: ClientSettings) -> Self {
        self.settings = settings;
        self
    }

    /// The client brand sent after joining (`None`: send none).
    #[must_use]
    pub fn brand(mut self, brand: Option<String>) -> Self {
        self.brand = brand;
        self
    }

    /// Mouse sensitivity (options.txt value, 0 … 1) for rotation steps.
    #[must_use]
    pub fn sensitivity(mut self, sensitivity: f32) -> Self {
        self.sensitivity = sensitivity;
        self
    }

    /// The aim's turn rate cap: at most `yaw` / `pitch` degrees per tick (defaults
    /// [`Rotation::MAX_YAW_PER_TICK`](crate::rotation::Rotation::MAX_YAW_PER_TICK) 14° /
    /// [`Rotation::MAX_PITCH_PER_TICK`](crate::rotation::Rotation::MAX_PITCH_PER_TICK) 10.5°).
    /// Every turn stays a whole number of mouse counts of the [`Client::sensitivity`]. The cap
    /// is a behaviour choice, not vanilla (a mouse has none; players turn 30–60° in a tick in
    /// fights); values that are not finite and positive keep the default.
    #[must_use]
    pub fn turn_rate(mut self, yaw: f64, pitch: f64) -> Self {
        self.turn_rate = (yaw, pitch);
        self
    }

    /// A screen (an open window, the player inventory) releases the movement keys, like
    /// vanilla (default on): every version's `setScreen` calls `KeyBinding.unpressAll`, and
    /// the screen takes the keyboard, so while it is open the player walks, jumps, sneaks and
    /// sprints as if no key were held (a sprint ends on the next movement step, a sneak too).
    /// The held [`Controls`](crate::Controls) apply again once it closes (1.12+ re-read the
    /// held keys then; on 1.8 it is the same as pressing them again). Off: the controls apply
    /// through screens (not vanilla; Grim checks clicking and closing while moving).
    ///
    /// 1.16.5's own inventory screen passes key presses through (`passEvents`): a movement key
    /// pressed while it is open applies (let go of a key held through the opening and press
    /// it again to walk). The OS key repeat of a key held through the opening is not modelled:
    /// it stays released, a vanilla-possible input. 1.8.9 and 1.12.2 screens take every key.
    /// Grim's MultiActionsC / MultiActionsD flag a click or a close while the server sees a
    /// sprint (also where vanilla allows it): let go of the sprint before clicking.
    #[must_use]
    pub fn gui_releases_keys(mut self, on: bool) -> Self {
        self.gui_releases_keys = on;
        self
    }

    /// The behaviour is frozen after this long without data from the server (default 1.5 s):
    /// the movement keys are released, the aim is dropped and the behaviour is not called;
    /// only the vanilla movement packet goes out. Vanilla clients have no such guard.
    ///
    /// The trade-off under lag: the server's movement check measures from the position at
    /// its last tick and allows only about 10 blocks for all the movement packets that queue
    /// up during a stall, so a bot that keeps running through a stall is set back. Shorter
    /// holds protect sooner but also freeze on a healthy quiet server (the time update comes
    /// once a second; 1 s would freeze on jitter alone). Sprinting covers about 9 blocks in
    /// 1.5 s plus the latency, sprint-jumping more; [`Client::silent_budget`] adds a distance
    /// limit on top. Nothing protects elytra flight (about 30 blocks a second).
    #[must_use]
    pub fn silent_hold(mut self, d: Duration) -> Self {
        self.silent_hold = d;
        self
    }

    /// Opt-in (default off): once the server has been silent for more than 100 ms and the
    /// player has moved `blocks` (3D distance) from where it was when the server last
    /// answered, the movement keys are released every tick (the sneak stays held) until the
    /// server answers again; the behaviour keeps running, and as with the hold, keys it set
    /// only once must be set again afterwards. Releasing keys is an input a player can
    /// make. Keep `blocks` + the latency's worth of movement + about 0.4 blocks of momentum
    /// under the server's 10-block allowance for a stall: about 6 is a good value. See
    /// [`Client::silent_hold`] for the full freeze. Values that are not finite and positive
    /// keep it off.
    #[must_use]
    pub fn silent_budget(mut self, blocks: f64) -> Self {
        self.silent_budget = (blocks.is_finite() && blocks > 0.0).then_some(blocks);
        self
    }

    /// Opt-in (default off): [`TeleportKind::Correction`](crate::TeleportKind::Correction)
    /// also matches the last 16 positions the client sent, not only the last one. A setback
    /// goes back to the server's last accepted position, which under lag can be several
    /// movement packets old; with this off such a setback reads as
    /// [`TeleportKind::Other`](crate::TeleportKind::Other). The trade-off: on, the engine
    /// records every sent position (a little work on each tick); off, the plain tick does
    /// none.
    #[must_use]
    pub fn correction_history(mut self, on: bool) -> Self {
        self.correction_history = on;
        self
    }

    /// 26.x: ticks without a contradicting slot update after which a window click counts as
    /// accepted (default
    /// [`DEFAULT_CLICK_SETTLE_TICKS`](crate::inventory::DEFAULT_CLICK_SETTLE_TICKS), 4; at
    /// least 1). 26.x has no click confirm: the server answers only a click it disagrees with,
    /// so the wait must cover the round trip (`ceil(rtt / 50 ms) + 1`). One click is in flight
    /// at a time, so this sets the click rate: about 20 / `ticks` clicks a second. Lower it on
    /// a fast link (1–2 on a LAN); too low and a late correction is blamed on the next click
    /// (the inventory still follows the server's slots). See
    /// [`Inventory::set_click_settle_ticks`](crate::inventory::Inventory::set_click_settle_ticks).
    /// Older versions wait for the server's confirm and ignore this.
    #[must_use]
    pub fn click_settle_ticks(mut self, ticks: u32) -> Self {
        self.click_settle_ticks = Some(ticks);
        self
    }

    /// The session fails after this long without data from the server (default 30 s, like
    /// vanilla's read timeout). Holds in the play state and, on 1.20.2+, between the packets
    /// of the configuration state (the first one and a reconfiguration). A write the server
    /// does not take for this long (it stopped reading) fails the session too.
    #[must_use]
    pub fn read_timeout(mut self, d: Duration) -> Self {
        self.read_timeout = d;
        self
    }

    /// Connecting plus login must finish within this time (default 30 s). On 1.20.2+ the
    /// configuration state that follows is not part of it: there the read timeout applies
    /// between packets ([`Client::read_timeout`]), as in vanilla.
    #[must_use]
    pub fn login_timeout(mut self, d: Duration) -> Self {
        self.login_timeout = d;
        self
    }

    /// Records every session's movement in the oracle's replay format (every version; the file
    /// is overwritten by each session; `MC=<row> oracle/run.sh replay --in <file>` runs it in
    /// vanilla). For debugging anticheat flags against vanilla. What the format cannot carry is
    /// written as `ghast_note` lines (explosion pushes, block changes after a column was first
    /// seen, respawns and world changes, gliding on 1.12.2, entity pushes and collisions, riding
    /// on 26.x). Best recorded in one world: a column of a second world at the same place keeps
    /// the first one's blocks.
    #[must_use]
    pub fn record(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.record = Some(path.into());
        self
    }

    /// What the world keeps besides block states. Default: nothing (no light, no biomes:
    /// the bot does not need them, and they cost memory and decoding time). A viewer that
    /// draws the world can turn them on; [`crate::WorldView::column`] gives the data.
    #[must_use]
    pub fn world_config(mut self, config: ghast_world::WorldConfig) -> Self {
        self.world_config = Some(config);
        self
    }

    /// Share the block storage of chunk sections with every other client given the same
    /// store (see [`ghast_world::SharedChunks`]): bots in the same area then hold one copy of
    /// each identical section instead of one each. Reads take no lock; a block change copies
    /// only the section it touches, for this bot only. Default: the store of the
    /// [`Swarm`](crate::Swarm) the client runs in; outside a swarm every bot owns its sections.
    /// Works on every version; bots on different versions can use the same store, but only bots
    /// on the same one share sections.
    ///
    /// ```no_run
    /// use ghast_client::{Account, Client, GameVersion, world::SharedChunks};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let cache = SharedChunks::new(); // one store for all bots of the process
    /// let mut clients = Vec::new();
    /// for i in 0..10 {
    ///     let client = Client::new(
    ///         "localhost:25565".parse()?,
    ///         GameVersion::V26_2,
    ///         Account::offline(&format!("Bot{i}"))?,
    ///     )
    ///     .shared_chunks(&cache);
    ///     clients.push(client);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn shared_chunks(mut self, cache: &ghast_world::SharedChunks) -> Self {
        self.shared_chunks = Some(cache.clone());
        self
    }

    /// The store a session of this client uses: its own, else that of the swarm it runs in.
    pub(crate) fn chunk_store(&self) -> Option<ghast_world::SharedChunks> {
        let own = self.shared_chunks.clone();
        own.or_else(crate::swarm::worker_chunks)
    }

    /// Keep the look still on a tick whose behaviour dug or placed when this tick's turn would
    /// take the crosshair off the clicked block, or that used an item without a block when the
    /// new look would pick one, or attacked / interacted with an entity (on by default). Grim's
    /// RotationPlace re-checks a dig / place / item use with the look of the movement packet
    /// that follows it; holding the mouse for one tick is what a player does anyway. The held
    /// turn continues on the next tick the behaviour aims. Only the behaviour's own actions
    /// count: the turn runs before the key handling, so the held buttons and queued presses
    /// pick with the look the turn reached, as vanilla's do.
    #[must_use]
    pub fn hold_turn_on_action(mut self, on: bool) -> Self {
        self.hold_turn_on_action = on;
        self
    }

    /// 1.8.9's terrain-screen keep-alive (default on, like vanilla): while the client waits
    /// for its first position after a join or a dimension change, vanilla's
    /// `DownloadingTerrainScreen` sends a keep-alive with id 0 on every 20th tick (only when
    /// the position takes 20 ticks or more). Grim 2.3.73 flags each one as BadPacketsO, as it
    /// does for the vanilla client. Off: never sent (not vanilla; the behaviour up to 0.5.7).
    /// No effect on 1.12.2 and later, whose loading screens send none.
    #[must_use]
    pub fn terrain_screen_keep_alive(mut self, on: bool) -> Self {
        self.terrain_screen_keep_alive = on;
        self
    }

    /// The most map items kept with [`Interests::MAPS`] (default
    /// [`MAX_MAPS`](crate::maps::MAX_MAPS) = 64, 16 KB each; at least
    /// [`MIN_MAX_MAPS`](crate::maps::MIN_MAX_MAPS)). Vanilla keeps every map a server sends;
    /// ghast drops the map updated longest ago to make room, never the ones in the hands, and
    /// counts each drop in [`TickEvents::maps_evicted`](crate::TickEvents::maps_evicted).
    /// Raise it near a large wall of map art when every map matters.
    #[must_use]
    pub fn max_maps(mut self, maps: usize) -> Self {
        self.max_maps = maps;
        self
    }

    /// Whether other entities push the player (default on, like vanilla). **Pushes happen only
    /// with entity tracking** ([`Interests::ENTITIES`] or [`Interests::ENTITY_TRACKING`]):
    /// without it the client knows no entities, so nothing pushes the bot and the crosshair
    /// sees blocks only. With it, on 1.12.2, 1.16.5 and 26.1+ mobs, players and boats around
    /// the player push it in the client's entity tick; the 1.8.9 client is never pushed by the
    /// client (the switch is a no-op there). **Off is not vanilla**: a vanilla client always applies
    /// these pushes itself; off keeps entity tracking (crosshair, attack, interact) without
    /// them. A behaviour can switch it at run time with [`TickContext::set_entity_push`](crate::TickContext::set_entity_push).
    #[must_use]
    pub fn entity_push(mut self, on: bool) -> Self {
        self.entity_push = on;
        self
    }

    /// **Not vanilla** (Grim 2.3 compatibility, off by default): on a tick whose feet height
    /// changed (a step-up or landing) but whose move stayed under the 0.03-block resend
    /// threshold, send the position anyway. Vanilla sends only the look / on-ground there,
    /// which Grim 2.3.73 sets back (soul sand → grass hops).
    #[must_use]
    pub fn force_step_position(mut self, on: bool) -> Self {
        self.force_step_position = if on {
            crate::sim::ForceStepPosition::Always
        } else {
            crate::sim::ForceStepPosition::Off
        };
        self
    }

    /// **Not vanilla**: [`Client::force_step_position`] with a choice of rule, e.g.
    /// [`ForceStepPosition::StepUpOnly`](crate::ForceStepPosition::StepUpOnly), which forces the
    /// position only on step-ups (on ground after the move, feet higher) and leaves sub-0.03
    /// falls and landings vanilla.
    #[must_use]
    pub fn force_step_position_mode(mut self, mode: crate::sim::ForceStepPosition) -> Self {
        self.force_step_position = mode;
        self
    }

    /// Server resource packs, the short form of [`Client::resource_packs`]: on (default),
    /// [`ResourcePackPolicy::AcceptRequired`](crate::packs::ResourcePackPolicy::AcceptRequired)
    /// (26.x: a pack the server requires is reported accepted, downloaded and loaded, optional
    /// ones declined; 1.8 – 1.16 packs carry no "required" flag, so every pack is taken); off,
    /// [`ResourcePackPolicy::DeclineAll`](crate::packs::ResourcePackPolicy::DeclineAll) (the
    /// server then usually disconnects). Nothing is downloaded unless
    /// `Client::download_resource_packs` (feature `resource-pack-download`) is set. A pack the
    /// vanilla client could not load (26.x a URL that is not `http` / `https`; 1.8 – 1.16 a
    /// `level://` world pack, or on 1.12+ a URL its check rejects) is answered "invalid URL" /
    /// "failed download" either way.
    #[must_use]
    pub fn accept_required_resource_packs(self, on: bool) -> Self {
        self.resource_packs(if on {
            crate::packs::ResourcePackPolicy::AcceptRequired
        } else {
            crate::packs::ResourcePackPolicy::DeclineAll
        })
    }

    /// The server address.
    #[must_use]
    pub fn address(&self) -> &TargetAddr {
        &self.address
    }

    /// The protocol version.
    #[must_use]
    pub fn version(&self) -> GameVersion {
        self.version
    }

    /// The account.
    #[must_use]
    pub fn account(&self) -> &Account {
        &self.account
    }

    /// Runs one session with `behavior` until the server ends it, the behaviour quits or an
    /// error occurs.
    pub async fn run<B: Behavior>(&self, behavior: &mut B) -> Result<SessionEnd, ClientError> {
        self.run_until(behavior, std::future::pending()).await
    }

    /// Like [`Client::run`], but also ends cleanly (the behaviour is stopped, the socket shut
    /// down) when `shutdown` completes.
    pub async fn run_until<B, S>(
        &self,
        behavior: &mut B,
        shutdown: S,
    ) -> Result<SessionEnd, ClientError>
    where
        B: Behavior,
        S: Future<Output = ()>,
    {
        let shutdown = std::pin::pin!(shutdown);
        // The version is chosen once: everything below is monomorphised per version (a
        // sub-version runs the instance of the version that serves it, with its own row).
        match self.version.instance() {
            #[cfg(feature = "v1_8")]
            GameVersion::V1_8_9 => sessions::<V1_8, B, S>(self, behavior, shutdown).await,
            #[cfg(feature = "v1_12_2")]
            GameVersion::V1_12_2 => sessions::<V1_12_2, B, S>(self, behavior, shutdown).await,
            #[cfg(feature = "v1_16_5")]
            GameVersion::V1_16_5 => sessions::<V1_16_5, B, S>(self, behavior, shutdown).await,
            #[cfg(feature = "v26_1")]
            GameVersion::V26_1 => sessions::<V26_1, B, S>(self, behavior, shutdown).await,
            #[cfg(feature = "v26_2")]
            GameVersion::V26_2 => sessions::<V26_2, B, S>(self, behavior, shutdown).await,
            #[cfg(feature = "v26_3")]
            GameVersion::V26_3 => sessions::<V26_3, B, S>(self, behavior, shutdown).await,
            #[cfg(feature = "v26_4")]
            GameVersion::V26_4 => sessions::<V26_4, B, S>(self, behavior, shutdown).await,
            #[allow(unreachable_patterns)]
            _ => {
                let _ = (behavior, shutdown);
                Err(ClientError::VersionNotEnabled(self.version))
            }
        }
    }
}

/// Reads more bytes into the decoder. Cancel safe.
async fn read_more<R: AsyncRead + Unpin>(
    rd: &mut R,
    dec: &mut FrameDecoder,
) -> std::io::Result<usize> {
    let buf = dec.reserve_read();
    let old = buf.len();
    let n = rd.read_buf(buf).await?;
    dec.commit(old);
    Ok(n)
}

/// Writes everything the encoder has queued. A peer that takes none of it for `limit` (it
/// stopped reading while its own packets may go on, so the read timeout does not see it) fails
/// the session.
async fn flush<W: AsyncWrite + Unpin>(
    wr: &mut W,
    enc: &mut FrameEncoder,
    limit: Duration,
) -> Result<(), ClientError> {
    let out = enc.out_mut();
    if out.is_empty() {
        return Ok(());
    }
    let mut write = std::pin::pin!(wr.write_all_buf(out));
    // Nearly every write fits the socket's buffer: done at the first poll, without a timer.
    let first = std::future::poll_fn(|cx| std::task::Poll::Ready(write.as_mut().poll(cx))).await;
    if let std::task::Poll::Ready(r) = first {
        return Ok(r?);
    }
    match tokio::time::timeout(limit, write).await {
        Ok(r) => Ok(r?),
        Err(_) => Err(ClientError::Timeout("the server stopped reading")),
    }
}

/// The instant `limit` from now. One no clock can hold (`Duration::MAX`) is years away, as in
/// tokio's own `timeout`.
pub(crate) fn deadline(limit: Duration) -> Instant {
    const FAR: Duration = Duration::from_secs(86_400 * 365 * 30);
    let now = Instant::now();
    now.checked_add(limit).unwrap_or_else(|| now + FAR)
}

/// A connection that follows a server transfer: the target and what the transfer carries.
struct Hop {
    address: TargetAddr,
    carried: Carried,
}

/// What a transfer carries to the next connection: the cookies (vanilla `TransferState`) and,
/// 26.4+, the transfer packet's properties for the next handshake's host.
#[derive(Default)]
struct Carried {
    cookies: Vec<(ghast_protocol::types::ByteString, bytes::Bytes)>,
    properties: Option<ghast_protocol::login::HostProperties>,
    /// How long the session was in play (none: it was sent on before).
    played: Duration,
}

impl Carried {
    fn take<V: ClientVersion>(wire: &mut V::Wire, played: Duration) -> Self {
        Carried {
            cookies: V::take_cookies(wire),
            properties: V::take_transfer_properties(wire),
            played,
        }
    }
}

/// Most transfers followed in a row.
const MAX_TRANSFERS: usize = 8;

/// A session that was in play for this long is no link of a transfer loop: the next transfer
/// is the first of a new row.
const TRANSFER_ROW_ENDS: Duration = Duration::from_secs(30);

/// How long the end of a session waits for the server: to take the last packets, then to close.
const CLOSE_WAIT: Duration = Duration::from_secs(1);

/// Whether a transfer from `from` to `to` would end the way through the proxy: the server chooses
/// the target, so it must not get a direct connection out of a bot that is behind one.
fn leaves_the_proxy(connector: &Connector, from: &TargetAddr, to: &TargetAddr) -> bool {
    connector.plan(from) == Some(true) && connector.plan(to) != Some(true)
}

/// One session, then the sessions of the transfers it follows.
async fn sessions<V, B, S>(
    client: &Client,
    behavior: &mut B,
    mut shutdown: Pin<&mut S>,
) -> Result<SessionEnd, ClientError>
where
    V: ClientVersion + HasSim,
    B: Behavior,
    S: Future<Output = ()>,
{
    let mut hop = None;
    let mut in_a_row = 0;
    let mut at = client.address.clone();
    loop {
        let (end, carried) =
            session::<V, B, S>(client, behavior, shutdown.as_mut(), hop.take()).await?;
        if carried.played >= TRANSFER_ROW_ENDS {
            in_a_row = 0;
        }
        match end {
            SessionEnd::Transferred { host, port }
                if client.follow_transfers && in_a_row < MAX_TRANSFERS =>
            {
                in_a_row += 1;
                match TargetAddr::new(&host, port) {
                    Ok(address) if leaves_the_proxy(&client.connector, &at, &address) => {
                        log::warn!(
                            "[{}] transfer to {host}:{port} not followed: it would leave the proxy",
                            client.account.name()
                        );
                        return Ok(SessionEnd::Transferred { host, port });
                    }
                    Ok(address) => {
                        log::info!(
                            "[{}] following the transfer to {host}:{port}",
                            client.account.name()
                        );
                        at.clone_from(&address);
                        hop = Some(Hop { address, carried });
                    }
                    Err(e) => {
                        log::warn!(
                            "[{}] cannot follow the transfer to {host}:{port}: {e}",
                            client.account.name()
                        );
                        return Ok(SessionEnd::Transferred { host, port });
                    }
                }
            }
            end => return Ok(end),
        }
    }
}

async fn session<V, B, S>(
    client: &Client,
    behavior: &mut B,
    mut shutdown: Pin<&mut S>,
    hop: Option<Hop>,
) -> Result<(SessionEnd, Carried), ClientError>
where
    V: ClientVersion + HasSim,
    B: Behavior,
    S: Future<Output = ()>,
{
    let name: Arc<str> = client.account.name().into();
    let mut dec = FrameDecoder::new();
    // Login and configuration packets (registries, profile) are partly kept for the session:
    // copied, they do not keep the receive buffers of those states alive.
    dec.set_detach_frames(true);
    let mut enc = FrameEncoder::new();
    let mut wire = V::wire_for(client.version);
    let transfer = hop.is_some();
    let (address, properties) = match hop {
        Some(h) => {
            V::put_cookies(&mut wire, h.carried.cookies);
            (h.address, h.carried.properties)
        }
        None => (client.address.clone(), client.host_properties.clone()),
    };
    // 26.4+ ServerConnectionDetails.hostForIntentPacket: `host?properties`.
    // Built after the connect: an SRV redirect changes the host (crate::srv).
    let properties = client
        .version
        .caps()
        .handshake_host_properties
        .then(|| properties.unwrap_or_default());
    // Configuration-state registries, applied to the world once it exists.
    let mut registries = Vec::new();
    // Server resource packs: the manager exists once a pack was offered; it lives on into play.
    let pack_setup = crate::packs::PackSetup {
        config: client.packs.clone(),
        facts: crate::packs::PackFacts::of(client.version),
        legacy_answer: V::PACK_ANSWER,
    };
    let mut packs: Option<Box<crate::packs::ServerPacks>> = None;
    let mut pack_io = crate::packs::PackIo::new(
        &client.packs,
        client.version,
        &client.connector,
        client.account.name(),
        client.account.uuid(),
    );
    // Configuration-state plugin messages, queued for the first tick.
    let mut payloads = crate::plugin_channel::ConfigPayloads::default();
    // The connection is encrypted (vanilla starts a chat session only then).
    let mut encrypted = false;

    // Boxed while it runs: its state would otherwise keep a slot in the session future for
    // the whole session.
    let login = Box::pin(async {
        // ConnectScreen: SRV record first, then the handshake names where it went.
        let conn = client.connector.connect_server(&address).await?;
        let (host, port) =
            crate::srv::intention_address(&address, &conn.address, properties.as_ref());
        let (mut rd, mut wr) = conn.stream.into_split();
        login::<V, _, _>(
            client,
            &mut rd,
            &mut wr,
            &mut dec,
            &mut enc,
            &mut wire,
            &mut encrypted,
            (&host, port, transfer),
        )
        .await
        .map(|end| (rd, wr, end))
    });
    // The login budget covers connecting and the login state; the configuration state that
    // follows (1.20.2+) waits at most the read timeout per read, like vanilla in every state.
    let (mut rd, mut wr, end) = tokio::select! {
        r = tokio::time::timeout(client.login_timeout, login) => match r {
            Ok(r) => r?,
            Err(_) => return Err(ClientError::Timeout("connect and login")),
        },
        () = shutdown.as_mut() => return Ok((SessionEnd::Shutdown, Carried::default())),
    };
    let end = match end {
        LoginEnd::Play => ConfigEnd::Play,
        LoginEnd::Configure => {
            let config = Box::pin(configure::<V, _, _, B>(
                client,
                &mut *behavior,
                &mut rd,
                &mut wr,
                &mut dec,
                &mut enc,
                &mut wire,
                &mut registries,
                &mut payloads,
                (&mut packs, &pack_setup, &mut pack_io),
            ));
            tokio::select! {
                r = config => r?,
                () = shutdown.as_mut() => return Ok((SessionEnd::Shutdown, Carried::default())),
            }
        }
    };
    match end {
        ConfigEnd::Play => {}
        ConfigEnd::Transfer { host, port } => {
            // Sent on during the configuration state: the connection closes.
            drop((rd, wr));
            return Ok((
                SessionEnd::Transferred { host, port },
                Carried::take::<V>(&mut wire, Duration::ZERO),
            ));
        }
        // Never in play: a refused login.
        ConfigEnd::Kicked(json) => return Err(ClientError::LoginRefused(chat_to_plain(&json))),
    }
    log::info!("[{name}] logged in to {address} ({})", client.version);
    // Play packets already received go to a buffer of their own.
    dec.set_detach_frames(false);
    dec.rehome();

    let opts = CoreOptions {
        name,
        caps: client.version.caps(),
        settings: client.settings.clone(),
        brand: client.brand.clone(),
        sensitivity: client.sensitivity,
        silent_hold: client.silent_hold,
        click_settle_ticks: client.click_settle_ticks,
        silent_budget_sq: client.silent_budget.map(|b| b * b),
        correction_history: client.correction_history,
        inventory: V::INVENTORY,
        hold_turn_on_action: client.hold_turn_on_action,
        packs: pack_setup,
        entity_push: client.entity_push,
        turn_rate: client.turn_rate,
        gui_releases_keys: client.gui_releases_keys,
        terrain_screen_keep_alive: client.terrain_screen_keep_alive,
        max_maps: client.max_maps,
    };
    let mut play = Play::<V, _, _> {
        rd,
        wr,
        dec,
        enc,
        engine: Engine::new(
            opts,
            V::new_sim(&crate::sim::SimOptions {
                record: client.record.clone(),
                force_step_position: client.force_step_position,
                entities: entity_config(behavior.interests(), V::GAME.caps()),
                world: client.world_config,
                shared_chunks: client.chunk_store(),
                profile_name: Some(client.account.name().to_string()),
            }),
        ),
        read_timeout: client.read_timeout,
        interests: Interests::NONE,
        inventory_ids: &[],
        core_filter: PacketFilter::none(),
        raw_ids: Vec::new(),
        raw_mask: [0; 4],
        world_errors: 0,
        wire,
        client,
        reconfigure: false,
        encrypted,
        keys_task: None,
        keys_checked: None,
        pack_io,
    };
    // Packs of the configuration state live on (their events come with the first tick).
    *play.engine.packs_mut() = packs;
    play.engine.flush_packs();
    for raw in &registries {
        play.engine.sim.registry_data(raw);
    }
    drop(registries);
    if let Some(p) = &client.plugins {
        play.engine.plugin_configuration(p, payloads);
    }
    V::configure_inventory(play.engine.inventory_mut(), &play.wire);
    V::feed_inventory_config(play.engine.inventory_mut(), &mut play.wire);
    let started = Instant::now();
    let result = play.run(behavior, shutdown).await;
    let played = started.elapsed();
    let reason = match &result {
        Ok(SessionEnd::Kicked { reason, .. }) => format!("kicked: {reason}"),
        Ok(SessionEnd::ServerClosed) => "server closed the connection".to_owned(),
        Ok(SessionEnd::Quit(r)) => format!("quit: {r}"),
        Ok(SessionEnd::Shutdown) => "shutdown".to_owned(),
        Ok(SessionEnd::Transferred { host, port }) => format!("transferred to {host}:{port}"),
        Err(e) => format!("error: {e}"),
    };
    play.engine.stop(behavior, &reason);
    let stats = play.dec.stats();
    log::info!(
        "[{}] session ended after {} ticks ({reason}); frames {} skipped {} (compressed {}), inflated {} B",
        play.engine.core_name(),
        play.engine.tick_count(),
        stats.frames,
        stats.skipped,
        stats.skipped_compressed,
        stats.inflated_bytes
    );
    if matches!(result, Ok(SessionEnd::Transferred { .. })) {
        play.close().await;
    }
    let carried = Carried::take::<V>(&mut play.wire, played);
    result.map(|end| (end, carried))
}

/// How a configuration phase ended.
enum ConfigEnd {
    /// Finished: the connection is in the play state.
    Play,
    /// The server sent a transfer.
    Transfer {
        /// Target host.
        host: String,
        /// Target port.
        port: u16,
    },
    /// The server ended the connection: its reason (a JSON text component).
    Kicked(String),
}

/// How the login ended.
enum LoginEnd {
    /// The connection is in the play state.
    Play,
    /// The connection is in the configuration state (1.20.2+).
    Configure,
}

/// Handshake and login. Returns once the connection is in the play state or (1.20.2+) in the
/// configuration state, with the login acknowledged and the brand and settings sent.
#[allow(clippy::too_many_arguments)] // the session's connection state, borrowed piecewise
async fn login<V, R, W>(
    client: &Client,
    rd: &mut R,
    wr: &mut W,
    dec: &mut FrameDecoder,
    enc: &mut FrameEncoder,
    wire: &mut V::Wire,
    encrypted: &mut bool,
    (host, port, transfer): (&str, u16, bool),
) -> Result<LoginEnd, ClientError>
where
    V: ClientVersion,
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    if transfer {
        V::write_transfer_handshake_for(enc, client.version, host, port)?;
    } else {
        V::write_handshake_for(enc, client.version, host, port)?;
    }
    V::write_login_start(enc, client.account.name(), client.account.uuid())?;
    flush(wr, enc, client.read_timeout).await?;
    // 26.4: the keys and the compression threshold waiting for the server's switch.
    let mut pending = PendingSwitch::default();
    loop {
        while let Some(raw) = dec.next_packet()? {
            let p = V::decode_login(&raw).map_err(|source| ClientError::Decode {
                state: State::Login,
                id: raw.id,
                source,
            })?;
            match p {
                None => {}
                Some(LoginInbound::Disconnect(reason)) => {
                    return Err(ClientError::LoginRefused(chat_to_plain(&reason)));
                }
                Some(LoginInbound::Compress(threshold)) => {
                    dec.set_compression(threshold);
                    enc.set_compression(threshold);
                }
                Some(LoginInbound::PluginRequest {
                    message_id,
                    channel,
                    data,
                }) => {
                    let answer = client
                        .plugins
                        .as_ref()
                        .and_then(|p| p.login_answer(&channel, &data));
                    let how = if answer.is_some() { "" } else { "not " };
                    log::debug!("login plugin request {message_id} on {channel}: {how}understood");
                    V::write_plugin_answer(enc, message_id, answer)?;
                    flush(wr, enc, client.read_timeout).await?;
                }
                Some(LoginInbound::EncryptionRequest {
                    server_id,
                    public_key,
                    verify_token,
                }) => {
                    let secret =
                        encryption::<V>(client, enc, &server_id, &public_key, &verify_token)
                            .await?;
                    flush(wr, enc, client.read_timeout).await?;
                    enc.enable_encryption(&secret);
                    dec.enable_encryption(&secret);
                    *encrypted = true;
                }
                Some(LoginInbound::EncryptionRequestUnauthenticated {
                    server_id,
                    public_key,
                    verify_token,
                }) => {
                    // handleHello without shouldAuthenticate: no session-server join.
                    let resp = ghast_auth::crypto::respond_to_encryption_request(
                        &server_id,
                        &public_key,
                        &verify_token,
                    )?;
                    V::write_encryption_response(
                        enc,
                        &resp.encrypted_shared_secret,
                        &resp.encrypted_verify_token,
                    )?;
                    flush(wr, enc, client.read_timeout).await?;
                    enc.enable_encryption(resp.shared_secret.as_bytes());
                    dec.enable_encryption(resp.shared_secret.as_bytes());
                    *encrypted = true;
                }
                Some(LoginInbound::CookieRequest(key)) => {
                    V::write_login_cookie_response_from(enc, &key, wire)?;
                    flush(wr, enc, client.read_timeout).await?;
                }
                Some(LoginInbound::KeyExchange {
                    salt,
                    server_id,
                    server_key,
                    should_authenticate,
                }) => {
                    let server = ghast_auth::key_exchange::ServerKey {
                        salt,
                        server_id: &server_id,
                        server_key: &server_key,
                        should_authenticate,
                    };
                    let keys = key_exchange(client, &server).await?;
                    V::write_key_response(enc, keys.client_key(), keys.signature())?;
                    flush(wr, enc, client.read_timeout).await?;
                    pending.keys = Some(keys);
                }
                Some(LoginInbound::SetupCompression(threshold)) => pending.threshold = threshold,
                Some(LoginInbound::ApplyOptions(switch)) => {
                    pending.apply(dec, enc, switch, V::write_options_applied)?;
                    *encrypted |= switch.encryption;
                    flush(wr, enc, client.read_timeout).await?;
                }
                Some(LoginInbound::Finished {
                    uuid,
                    username,
                    switch,
                }) => {
                    log::debug!("login finished: {username} {uuid:?}");
                    // ClientHandshakePacketListenerImpl.handleLoginFinished: the options switch
                    // around the acknowledgement, then the brand, the mod list and the client
                    // information.
                    pending.apply(dec, enc, switch, V::write_login_acknowledged)?;
                    *encrypted |= switch.encryption;
                    if let Some(brand) = &client.brand {
                        let b = ConfigOutbound::Brand(brand.clone());
                        V::write_configuration(enc, &b, wire)?;
                    }
                    V::write_mod_list(enc)?;
                    let settings = ConfigOutbound::Settings(client.settings.clone());
                    V::write_configuration(enc, &settings, wire)?;
                    announce_channels::<V>(client, enc, wire)?;
                    flush(wr, enc, client.read_timeout).await?;
                    return Ok(LoginEnd::Configure);
                }
                Some(LoginInbound::Success { uuid, username }) => {
                    log::debug!("login success: {username} {uuid:?}");
                    if V::GAME.caps().configuration_state {
                        // ClientHandshakePacketListenerImpl.handleLoginFinished: acknowledge,
                        // then the brand and the client information.
                        V::write_login_acknowledged(enc)?;
                        if let Some(brand) = &client.brand {
                            let b = ConfigOutbound::Brand(brand.clone());
                            V::write_configuration(enc, &b, wire)?;
                        }
                        let settings = ConfigOutbound::Settings(client.settings.clone());
                        V::write_configuration(enc, &settings, wire)?;
                        announce_channels::<V>(client, enc, wire)?;
                        flush(wr, enc, client.read_timeout).await?;
                        return Ok(LoginEnd::Configure);
                    }
                    return Ok(LoginEnd::Play);
                }
            }
        }
        if read_more(rd, dec).await? == 0 {
            return Err(ClientError::LoginClosed);
        }
    }
}

/// The configuration state's register message after the client information
/// ([`Client::register_plugin_channels`]; vanilla sends none).
fn announce_channels<V: ClientVersion>(
    client: &Client,
    enc: &mut FrameEncoder,
    wire: &mut V::Wire,
) -> Result<(), ClientError> {
    let plugins = client.plugins.as_ref();
    if let Some(m) = plugins.and_then(|p| p.announcement(V::GAME)) {
        V::write_configuration(enc, &ConfigOutbound::PluginMessage(m), wire)?;
    }
    Ok(())
}

/// The built-in data packs of the vanilla client (`KnownPacksManager`): core and the feature
/// packs, all in the `minecraft` namespace.
const VANILLA_PACKS: &[&str] = &[
    "core",
    "minecart_improvements",
    "redstone_experiments",
    "trade_rebalance",
];

/// The configuration state (1.20.2+), until the server finishes it. Registry data is collected
/// into `registries` (raw) for the world, the wanted plugin messages into `payloads` (for the
/// first tick's events).
#[allow(clippy::too_many_arguments)] // the session's connection state, borrowed piecewise
async fn configure<V, R, W, B>(
    client: &Client,
    behavior: &mut B,
    rd: &mut R,
    wr: &mut W,
    dec: &mut FrameDecoder,
    enc: &mut FrameEncoder,
    wire: &mut V::Wire,
    registries: &mut Vec<RawPacket>,
    payloads: &mut crate::plugin_channel::ConfigPayloads,
    (packs, pack_setup, pack_io): ConfigPacks<'_>,
) -> Result<ConfigEnd, ClientError>
where
    V: ClientVersion,
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    B: Behavior,
{
    // Of the session's version, not of `V`: a 26.4.1 server names its packs 26.4.1.
    let family = client.version.protocol_info().game_versions;
    // Pack timers count client ticks from the wall clock here (no tick loop in this state).
    let mut pack_clock = crate::packs::PackClock::new();
    loop {
        while let Some(raw) = dec.next_packet()? {
            if raw.id == V::CONFIG_PAYLOAD_ID
                && let Some(p) = &client.plugins
                && let Some(m) = p.wanted(V::GAME, &raw.body)
            {
                let reply = p.configuration_answers(V::GAME, &m);
                payloads.push(m);
                if !reply.is_empty() {
                    for a in reply {
                        V::write_configuration(enc, &ConfigOutbound::PluginMessage(a), wire)?;
                    }
                    flush(wr, enc, client.read_timeout).await?;
                }
                continue;
            }
            let p = V::decode_configuration(&raw, wire).map_err(|source| ClientError::Decode {
                state: State::Configuration,
                id: raw.id,
                source,
            })?;
            let Some(p) = p else { continue };
            let reply = match p {
                ConfigInbound::KeepAlive(id) => vec![ConfigOutbound::KeepAlive(id)],
                ConfigInbound::Ping(id) => vec![ConfigOutbound::Pong(id)],
                ConfigInbound::Finish => {
                    V::write_configuration(enc, &ConfigOutbound::Finish, wire)?;
                    flush(wr, enc, client.read_timeout).await?;
                    log::debug!("configuration done ({} registries)", registries.len());
                    return Ok(ConfigEnd::Play);
                }
                ConfigInbound::Disconnect(json) => return Ok(ConfigEnd::Kicked(json)),
                ConfigInbound::SelectKnownPacks(packs) => {
                    // The vanilla packs of this version family (the server's own patch).
                    let known: Vec<KnownPack> = packs
                        .into_iter()
                        .filter(|k| {
                            &*k.namespace == "minecraft"
                                && VANILLA_PACKS.contains(&&*k.id)
                                && family.contains(&&*k.version)
                        })
                        .collect();
                    vec![ConfigOutbound::SelectKnownPacks(known)]
                }
                ConfigInbound::RegistryData(raw) => {
                    V::note_registry(&raw, wire);
                    registries.push(raw);
                    continue;
                }
                ConfigInbound::ResourcePackPush(offer) => {
                    pack_clock.sync(packs.as_deref_mut());
                    let p = packs.get_or_insert_with(|| ServerPacks::new(pack_setup));
                    p.offer(*offer);
                    pack_io.pump(Some(p));
                    crate::packs::config_answers(p)
                }
                ConfigInbound::ResourcePackPop(id) => {
                    // No pack yet: nothing to remove (vanilla's empty manager).
                    let Some(p) = packs.as_deref_mut() else {
                        continue;
                    };
                    pack_clock.sync(Some(&mut *p));
                    p.pop(id);
                    // A removed pack's real download stops.
                    pack_io.pump(Some(&mut *p));
                    crate::packs::config_answers(p)
                }
                ConfigInbound::CookieRequest(key) => vec![ConfigOutbound::CookieResponse { key }],
                ConfigInbound::CodeOfConduct(text) => {
                    log::info!("server code of conduct (accepted): {text}");
                    vec![ConfigOutbound::AcceptCodeOfConduct]
                }
                ConfigInbound::Transfer(to) => {
                    let (host, port) = to.rsplit_once(':').unwrap_or((&to, "25565"));
                    return Ok(ConfigEnd::Transfer {
                        host: host.to_owned(),
                        port: port.parse().unwrap_or(25565),
                    });
                }
                ConfigInbound::ShowDialog(d) => {
                    configuration_dialog(client.account.name(), behavior, *d)
                }
                // A dialog left open closes; nothing is sent.
                ConfigInbound::ClearDialog => continue,
            };
            for o in &reply {
                V::write_configuration(enc, o, wire)?;
            }
            flush(wr, enc, client.read_timeout).await?;
        }
        // Vanilla's read timeout holds between packets in every state (a proxy or a queue may
        // keep the client here for minutes with keep-alives). Delayed pack answers and real
        // downloads go out meanwhile without ending the wait.
        let read_by = deadline(client.read_timeout);
        loop {
            let pack_wake = pack_clock.wake(packs.as_deref());
            let wake = tokio::select! {
                biased;
                r = tokio::time::timeout_at(read_by, read_more(rd, dec)) => ConfigWake::Read(r),
                () = crate::packs::sleep_until(pack_wake) => ConfigWake::Packs,
                d = pack_io.next(), if pack_io.busy() => ConfigWake::Download(d),
            };
            let p = match wake {
                ConfigWake::Read(Ok(n)) => {
                    if n? == 0 {
                        return Err(ClientError::LoginClosed);
                    }
                    break;
                }
                ConfigWake::Read(Err(_)) => {
                    return Err(ClientError::Timeout(
                        "no data from the server in the configuration state",
                    ));
                }
                ConfigWake::Packs => {
                    pack_clock.sync(packs.as_deref_mut());
                    packs.as_deref_mut()
                }
                ConfigWake::Download(d) => {
                    if let Some(p) = packs.as_deref_mut() {
                        pack_io.finish(d, p);
                    }
                    packs.as_deref_mut()
                }
            };
            if let Some(p) = p {
                pack_io.pump(Some(&mut *p));
                for o in &crate::packs::config_answers(p) {
                    V::write_configuration(enc, o, wire)?;
                }
                flush(wr, enc, client.read_timeout).await?;
            }
        }
    }
}

/// The configuration state's share of the session's resource packs: the manager (created on
/// the first offer), its setup and the downloads.
type ConfigPacks<'a> = (
    &'a mut Option<Box<ServerPacks>>,
    &'a crate::packs::PackSetup,
    &'a mut crate::packs::PackIo,
);

/// What woke the configuration state's wait.
enum ConfigWake {
    Read(Result<std::io::Result<usize>, tokio::time::error::Elapsed>),
    Packs,
    Download(crate::packs::PackDone),
}

/// A dialog shown during the configuration state: the behaviour's answers
/// ([`Behavior::configuration_dialog`]) as the packets vanilla sends there. Commands do nothing
/// in this state (vanilla logs them); a dialog an answer opens is offered again (at most 16 in a
/// row).
fn configuration_dialog<B: Behavior>(
    name: &str,
    behavior: &mut B,
    dialog: crate::dialog::Dialog,
) -> Vec<ConfigOutbound> {
    use crate::dialog::{Effect, Next};
    let mut out = Vec::new();
    if !behavior.interests().contains(Interests::DIALOGS) {
        log::warn!(
            "[{name}] the server shows a dialog during configuration ({:?}, \"{}\"); no behaviour \
             answers dialogs (Interests::DIALOGS), so the server may wait for an answer",
            dialog.kind,
            dialog.title
        );
        return out;
    }
    log::info!("[{name}] configuration dialog \"{}\"", dialog.title);
    let mut current = dialog;
    for _ in 0..16 {
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            behavior.configuration_dialog(&current)
        }));
        let answer = match answer {
            Ok(Some(a)) => a,
            Ok(None) => break,
            Err(_) => {
                log::error!(
                    "[{name}] behaviour {} panicked in configuration_dialog",
                    behavior.name()
                );
                break;
            }
        };
        let (effect, next) = match crate::dialog::resolve(&current, &answer) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("[{name}] configuration dialog answer refused: {e}");
                break;
            }
        };
        match effect {
            Effect::Nothing => {}
            Effect::Custom { id, payload } => out.push(ConfigOutbound::CustomClickAction {
                id,
                payload: crate::dialog::payload_nbt(payload.as_ref()),
            }),
            Effect::Command(c) => {
                // ClientConfigurationPacketListenerImpl: the dialog stays open.
                log::warn!("[{name}] commands are not supported in configuration phase: {c:?}");
                break;
            }
        }
        match next {
            Next::Open(d) => current = (*d).clone(),
            _ => break,
        }
    }
    out
}

/// What a 26.4+ login keeps until the server switches it on (vanilla
/// `ClientHandshakePacketListenerImpl.pendingSessionKeys` / `pendingCompressionThreshold`).
#[derive(Default)]
struct PendingSwitch {
    /// The key exchange's stream keys.
    keys: Option<ghast_auth::key_exchange::KeyResponse>,
    /// The last `setup_compression` threshold (0 before one).
    threshold: i32,
}

impl PendingSwitch {
    /// `applyConnectionOptions`: the inbound direction switches at once, the answer goes out
    /// in the old framing (the encoder frames a packet when it is written), then the outbound
    /// direction switches.
    fn apply(
        &mut self,
        dec: &mut FrameDecoder,
        enc: &mut FrameEncoder,
        switch: crate::common::ConnectionSwitch,
        answer: impl FnOnce(&mut FrameEncoder) -> Result<(), ghast_protocol::EncodeError>,
    ) -> Result<(), ClientError> {
        if switch.encryption && self.keys.is_none() {
            return Err(ClientError::Protocol(
                "the server switched encryption on before the key exchange",
            ));
        }
        if let Some(k) = self.keys.as_ref().filter(|_| switch.encryption) {
            dec.enable_encryption_with_iv(&k.inbound().key, &k.inbound().iv);
        }
        if switch.compression {
            dec.set_compression(self.threshold);
        }
        answer(enc)?;
        if switch.encryption
            && let Some(k) = self.keys.take()
        {
            enc.enable_encryption_with_iv(&k.outbound().key, &k.outbound().iv);
        }
        if switch.compression {
            enc.set_compression(self.threshold);
        }
        Ok(())
    }
}

/// Answers a 26.4+ `key` packet: the client's key pair and signature, after the session-server
/// join when the server authenticates (`handleKey` → `authenticateServer` with the keys'
/// authentication digest).
async fn key_exchange(
    client: &Client,
    server: &ghast_auth::key_exchange::ServerKey<'_>,
) -> Result<ghast_auth::key_exchange::KeyResponse, ClientError> {
    let keys = ghast_auth::key_exchange::respond_to_key_packet(
        server,
        client.account.name(),
        client.version.protocol(),
    )?;
    if server.should_authenticate {
        match &client.account {
            Account::Offline(_) => return Err(ClientError::OnlineModeRequired),
            #[cfg(feature = "microsoft")]
            Account::Microsoft { session, auth } => {
                auth.join_server(
                    &session.access_token,
                    session.profile.id,
                    keys.join_digest(),
                )
                .await?;
            }
        }
    }
    Ok(keys)
}

/// Answers an encryption request; returns the shared secret to enable.
// `V` is only used for online mode.
#[cfg_attr(
    not(feature = "microsoft"),
    allow(clippy::extra_unused_type_parameters)
)]
async fn encryption<V: ClientVersion>(
    client: &Client,
    enc: &mut FrameEncoder,
    server_id: &str,
    public_key: &[u8],
    verify_token: &[u8],
) -> Result<[u8; 16], ClientError> {
    match &client.account {
        Account::Offline(_) => {
            let _ = (enc, server_id, public_key, verify_token);
            Err(ClientError::OnlineModeRequired)
        }
        #[cfg(feature = "microsoft")]
        Account::Microsoft { session, auth } => {
            let resp = ghast_auth::crypto::respond_to_encryption_request(
                server_id,
                public_key,
                verify_token,
            )?;
            auth.join_server(&session.access_token, session.profile.id, &resp.server_hash)
                .await?;
            V::write_encryption_response(
                enc,
                &resp.encrypted_shared_secret,
                &resp.encrypted_verify_token,
            )?;
            Ok(*resp.shared_secret.as_bytes())
        }
    }
}

/// The play state of one session.
struct Play<'c, V: ClientVersion + HasSim, R, W> {
    rd: R,
    wr: W,
    dec: FrameDecoder,
    enc: FrameEncoder,
    engine: Engine<V::Sim>,
    read_timeout: Duration,
    interests: Interests,
    /// The inventory's state-dependent packets in the filter ([`ClientVersion::inventory_packet_ids`]).
    inventory_ids: &'static [i32],
    /// The filter without the behaviour's raw tap: only these packets reach the inventory (a
    /// tapped `declare_recipes` without `Interests::RECIPES` is copied, not decoded and kept).
    core_filter: PacketFilter,
    /// Packet ids copied for the behaviour (`Behavior::raw_packets`), as a bit set.
    raw_ids: Vec<i32>,
    raw_mask: [u64; 4],
    /// World packets the world rejected (malformed chunk data).
    world_errors: u64,
    /// The version's wire state (sequence numbers, chat acknowledgements).
    wire: V::Wire,
    client: &'c Client,
    /// The server moved the connection to the configuration state (1.20.2+).
    reconfigure: bool,
    /// The connection is encrypted (signed chat needs it).
    encrypted: bool,
    /// A profile key pair request in flight.
    keys_task: Option<KeysTask<'c>>,
    /// When the key pair was last checked for a refresh (vanilla: at most hourly).
    keys_checked: Option<Instant>,
    /// Real resource pack downloads ([`crate::packs`]; idle without the feature).
    pack_io: crate::packs::PackIo,
}

/// A profile key pair request (`ProfileKeyPairManager.prepareKeyPair`).
type KeysTask<'c> = Pin<Box<dyn Future<Output = Result<ProfileKeys, String>> + Send + 'c>>;

/// The entity tracking the interests ask for: positions and metadata (item stacks, sneak /
/// pose flags); equipment and other entities' effects only with
/// [`Interests::ENTITY_EQUIPMENT`] (else not decoded, cheaper), except for the entity types
/// whose click answers read them.
pub(crate) fn entity_config(
    interests: Interests,
    caps: &crate::version::Capabilities,
) -> Option<ghast_entity::Config> {
    let metadata = interests.contains(Interests::ENTITIES);
    (metadata || interests.contains(Interests::ENTITY_TRACKING)).then(|| {
        let list = interests.contains(Interests::PLAYER_LIST);
        let equipment = interests.contains(Interests::ENTITY_EQUIPMENT);
        ghast_entity::Config::default()
            .with_metadata(metadata)
            .with_equipment(equipment)
            .with_effects(equipment)
            .with_item_data(interests.contains(Interests::ENTITY_DETAILS))
            .with_max_health(interests.contains(Interests::ENTITY_DETAILS))
            // Except what a right click on an entity reads (26.x: a saddle, horse armor, an
            // allay's item, a zombie villager's weakness): those types' equipment and effects.
            .with_kept_types(crate::interact::kept_types(caps.data))
            .with_player_list(list)
            // Without the tab list, still each player's name and game mode where the client
            // pushes the player itself: pushes are judged by the pusher's team under its
            // profile name, spectators do not push, and vanilla skips a player spawn whose
            // profile is not in the tab list. Older versions decode no player_info then, unless
            // orbs follow players (`ENTITY_PHYSICS`): spectators are never followed.
            .with_player_names(
                !list && (caps.client_entity_push || interests.contains(Interests::ENTITY_PHYSICS)),
            )
            .with_events(interests.contains(Interests::ENTITY_EVENTS))
            .with_skins(interests.contains(Interests::PLAYER_SKINS))
            // What the vanilla client draws and picks (interpolated positions) and the
            // per-entity clocks.
            .with_client_motion(true)
    })
}

/// What woke the play loop.
enum Wake {
    Read(std::io::Result<usize>),
    Tick,
    Shutdown,
    Keys(Box<Result<ProfileKeys, String>>),
    /// A resource pack download batch ended.
    Pack(Box<crate::packs::PackDone>),
}

impl<'c, V, R, W> Play<'c, V, R, W>
where
    V: ClientVersion + HasSim,
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    /// The cached key pair, if any.
    fn cached_keys(&self) -> Option<Arc<ProfileKeys>> {
        self.client.profile_keys.lock().ok().and_then(|k| k.clone())
    }

    /// handleLogin on an online-mode connection (26.1: encrypted; 26.2+: the login packet's
    /// `onlineMode`): `prepareKeyPair` — the cached pair right away unless it is due for a
    /// refresh, else a request.
    fn on_join(&mut self) {
        if !V::online_mode(&self.wire, self.encrypted) || !self.client.signed_chat {
            return;
        }
        match self.cached_keys() {
            Some(k) if !k.due_refresh() => self.start_chat_session(&k),
            cached => {
                if !self.request_keys()
                    && let Some(k) = cached
                {
                    // Nothing to refresh with (no account service): keep using it.
                    self.start_chat_session(&k);
                }
            }
        }
    }

    fn start_chat_session(&mut self, keys: &Arc<ProfileKeys>) {
        if V::begin_chat_session(&mut self.wire, keys, self.client.account.uuid()) {
            log::debug!("[{}] chat session started", self.engine.name());
            self.engine.request_chat_session();
        }
    }

    /// Starts a key pair request if the account can make one; `false` if not.
    fn request_keys(&mut self) -> bool {
        if self.keys_task.is_some() {
            return true;
        }
        self.keys_checked = Some(Instant::now());
        match &self.client.account {
            Account::Offline(_) => false,
            #[cfg(feature = "microsoft")]
            Account::Microsoft { session, auth } => {
                let (auth, token) = (auth.clone(), session.access_token.clone());
                self.keys_task = Some(Box::pin(async move {
                    auth.profile_keys(&token).await.map_err(|e| e.to_string())
                }));
                true
            }
        }
    }

    /// The key pair request finished.
    fn keys_done(&mut self, r: Result<ProfileKeys, String>) {
        self.keys_task = None;
        match r {
            Ok(k) => {
                let k = Arc::new(k);
                if let Ok(mut c) = self.client.profile_keys.lock() {
                    *c = Some(k.clone());
                }
                if self.engine.joined() {
                    self.start_chat_session(&k);
                }
            }
            Err(e) => {
                // Vanilla logs it and keeps the cached pair (chat stays unsigned without one).
                log::warn!(
                    "[{}] profile key pair request failed: {e}",
                    self.engine.name()
                );
                if let Some(k) = self.cached_keys()
                    && self.engine.joined()
                {
                    self.start_chat_session(&k);
                }
            }
        }
    }

    /// ClientPacketListener.tick: `shouldRefreshKeyPair` (at most hourly, once due).
    fn maybe_refresh_keys(&mut self) {
        if self.keys_task.is_some()
            || !V::online_mode(&self.wire, self.encrypted)
            || !self.client.signed_chat
        {
            return;
        }
        let hour = Duration::from_secs(3600);
        if self.keys_checked.is_some_and(|t| t.elapsed() < hour) {
            return;
        }
        if self.cached_keys().is_some_and(|k| k.due_refresh()) {
            self.request_keys();
        } else {
            self.keys_checked = Some(Instant::now());
        }
    }

    fn set_filter(&mut self, interests: Interests, raw: &[i32]) {
        // switching the server's recipes and tags off frees them (they come back only on the
        // next join or `/reload`)
        if self.interests.contains(Interests::RECIPES) && !interests.contains(Interests::RECIPES) {
            self.engine.inventory_mut().clear_server_data();
        }
        self.interests = interests;
        raw.clone_into(&mut self.raw_ids);
        self.raw_mask = [0; 4];
        for &id in raw {
            if (0..256).contains(&id) {
                self.raw_mask[id as usize >> 6] |= 1 << (id & 63);
            }
        }
        self.engine
            .sim
            .collect_block_updates(interests.contains(Interests::BLOCK_UPDATES));
        self.engine
            .track_teams(interests.contains(Interests::TEAMS));
        self.engine
            .track_scoreboard(interests.contains(Interests::SCOREBOARD));
        self.engine.track_maps(interests.contains(Interests::MAPS));
        self.engine
            .track_dialogs(interests.contains(Interests::DIALOGS));
        self.engine.track_hud(
            interests.contains(Interests::HUD),
            interests.contains(Interests::CHAT),
        );
        // Entity tracking follows the interests at run time (a tracker started late begins
        // empty: entities spawned before are not known until the server sends them again).
        self.engine
            .sim
            .set_entities(entity_config(interests, V::GAME.caps()));
        self.engine
            .sim
            .set_entity_physics(interests.contains(Interests::ENTITY_PHYSICS));
        let mut filter: PacketFilter = V::play_filter(interests);
        for id in self.engine.sim.entity_packet_ids() {
            filter.insert(id);
        }
        for id in self.engine.sim.world_packet_ids() {
            filter.insert(id);
        }
        self.inventory_ids = V::inventory_packet_ids(self.engine.inventory_mut());
        for &id in self.inventory_ids {
            filter.insert(id);
        }
        self.core_filter = filter;
        for &id in raw {
            filter.insert(id);
        }
        // Plugin channels: the payloads pass to be matched by channel, never to the core.
        let plugins = self.client.plugins.as_ref();
        if plugins.is_some_and(|p| p.reads_payloads()) {
            filter.insert(V::PLAY_PAYLOAD_ID);
        }
        self.dec.set_filter(filter);
    }

    /// Applies a packet filter change the sim asked for (it reads more packets from now on).
    fn refilter_if_dirty(&mut self) {
        let inventory = V::inventory_packet_ids(self.engine.inventory_mut()) != self.inventory_ids;
        if self.engine.sim.take_filter_dirty() || inventory {
            let raw = self.raw_ids.clone();
            self.set_filter(self.interests, &raw);
        }
    }

    /// Logs (rate-limited) and optionally dumps a world packet the world rejected.
    fn bad_world_packet(&mut self, raw: &RawPacket, e: &ghast_world::WorldError) {
        self.world_errors += 1;
        let n = self.world_errors;
        if n <= 3 || n.is_power_of_two() {
            log::warn!(
                "[{}] bad world packet 0x{:02x} ({} bytes): {e} ({n} so far)",
                self.engine.name(),
                raw.id,
                raw.body.len()
            );
        }
        // Opt-in capture for bug reports: GHAST_DUMP_BAD_CHUNK=<dir> writes the first few
        // rejected bodies there.
        if n <= 8
            && let Some(dir) = std::env::var_os("GHAST_DUMP_BAD_CHUNK")
        {
            let path = std::path::Path::new(&dir).join(format!(
                "ghast-bad-world-{}-0x{:02x}-{n}.bin",
                std::process::id(),
                raw.id
            ));
            match std::fs::write(&path, &raw.body) {
                Ok(()) => log::warn!("[{}] wrote {}", self.engine.name(), path.display()),
                Err(err) => log::warn!("cannot write {}: {err}", path.display()),
            }
        }
    }

    /// Encodes the engine's outbound packets.
    fn encode_outbound(&mut self) -> Result<(), ClientError> {
        // Download batches the pack manager asked for start now (nothing without the feature).
        self.pack_io.pump(self.engine.packs_mut().as_deref_mut());
        let tick = self.engine.tick_count();
        let out = self.engine.outbound();
        V::prepare_play(out, &mut self.wire);
        let mut res = Ok(());
        for p in out.drain(..) {
            log::trace!(target: "ghast::packets", "t{tick} -> {p:?}");
            if let Err(e) = V::write_play(&mut self.enc, &p, &mut self.wire) {
                res = Err(e);
                break;
            }
        }
        out.clear();
        self.engine
            .note_sequence(V::prediction_sequence(&self.wire));
        res.map_err(ClientError::from)
    }

    /// Decodes and applies everything buffered. Returns a session end on kick.
    fn drain_inbound(&mut self) -> Result<Option<SessionEnd>, ClientError> {
        let mut at = None;
        while let Some(raw) = self.dec.next_packet()? {
            log::trace!(
                target: "ghast::packets",
                "t{} <- 0x{:02x} ({} B)",
                self.engine.tick_count(),
                raw.id,
                raw.body.len()
            );
            if (0..256).contains(&raw.id)
                && self.raw_mask[raw.id as usize >> 6] & (1 << (raw.id & 63)) != 0
            {
                let at = *at.get_or_insert_with(std::time::Instant::now);
                self.engine.push_raw(crate::engine::RawInbound {
                    id: raw.id,
                    body: raw.body.clone(),
                    at,
                });
            }
            if raw.id == V::PLAY_PAYLOAD_ID
                && let Some(p) = &self.client.plugins
                && let Some(m) = p.wanted(V::GAME, &raw.body)
            {
                self.engine.plugin_inbound(p, m);
            }
            match self.engine.sim.world_packet(&raw) {
                Ok(()) => {}
                Err(SimError::Decode(source)) => {
                    return Err(ClientError::Decode {
                        state: State::Play,
                        id: raw.id,
                        source,
                    });
                }
                Err(SimError::World(e)) => {
                    // Malformed chunk data for one column: the world has unloaded that column
                    // (never guessed as air); the session goes on, like vanilla, which logs the
                    // failed task and keeps playing.
                    self.bad_world_packet(&raw, &e);
                    continue;
                }
            }
            // The sim may read more packets from this one on (26.1: the first boat seen starts
            // the vehicle tracker): the rest of this read is decoded with the new filter.
            self.refilter_if_dirty();
            // A prediction answer may have moved the player back (a restored block held it).
            self.engine.sync_snap();
            // 26.1 handleMoveVehicle answers at once (sent with this read's replies).
            if let Some(o) = self.engine.sim.take_reply() {
                self.engine.outbound().push(o);
            }
            // 1.20.2+ mount screens read the entity (type, saddle / body slots).
            let mount_eid = V::mount_screen_entity(&raw);
            if let Some(eid) = mount_eid {
                let mount = self.engine.sim.mount_info(eid);
                V::open_mount_screen(self.engine.inventory_mut(), &raw, mount).map_err(
                    |source| ClientError::Decode {
                        state: State::Play,
                        id: raw.id,
                        source,
                    },
                )?;
            }
            // The inventory answers window confirms itself (exactly once).
            let inv = if self.core_filter.contains(raw.id) {
                V::inventory_packet(self.engine.inventory_mut(), &raw).map_err(|source| {
                    ClientError::Decode {
                        state: State::Play,
                        id: raw.id,
                        source,
                    }
                })?
            } else {
                None
            };
            if let Some(o) = inv {
                self.engine
                    .outbound()
                    .push(crate::common::Outbound::Inventory(o));
            }
            if self.core_filter.contains(raw.id) {
                self.engine.hands_changed();
            }
            // A merchant window opened or closed: the rest of this read is decoded with its
            // offers passing or dropped again.
            self.refilter_if_dirty();
            // Mount screens: another open screen is gone; 1.8 – 1.16.5: their slot rules from the
            // tracked entity.
            if let Some(eid) = mount_eid {
                self.engine.mount_screen_opened(eid);
            }
            // 1.8 – 1.16 resource packs go to the pack manager here (no id; nothing to decode
            // for later).
            if let Some(offer) = V::resource_pack(&raw).map_err(|source| ClientError::Decode {
                state: State::Play,
                id: raw.id,
                source,
            })? {
                self.engine.pack_offer(offer);
            }
            let p = V::decode_play(&raw, &mut self.wire).map_err(|source| ClientError::Decode {
                state: State::Play,
                id: raw.id,
                source,
            })?;
            // Like the other replies of the game thread: behind a keep-alive of the same read.
            if let Some(p) = V::wire_reply(&mut self.wire)? {
                self.engine.outbound().push(crate::common::Outbound::Raw(p));
            }
            // A new level restarts the prediction sequence: the tick's predictions count from it.
            if matches!(p, Some(Inbound::JoinGame(_) | Inbound::Respawn { .. })) {
                self.engine
                    .note_sequence(V::prediction_sequence(&self.wire));
            }
            match p {
                None => {}
                Some(Inbound::Disconnect(json)) => {
                    let reason = chat_to_plain(&json);
                    log::warn!("[{}] kicked: {reason}", self.engine.core_name());
                    return Ok(Some(SessionEnd::Kicked {
                        reason,
                        json: json.to_string(),
                    }));
                }
                Some(Inbound::StartConfiguration) => {
                    // Everything after this packet is configuration state: stop here.
                    self.engine.handle(Inbound::StartConfiguration);
                    self.reconfigure = true;
                    return Ok(None);
                }
                Some(Inbound::Transfer { host, port }) => {
                    // ClientCommonPacketListenerImpl.handleTransfer: leave for the target.
                    log::info!(
                        "[{}] server transfer to {host}:{port}",
                        self.engine.core_name()
                    );
                    return Ok(Some(SessionEnd::Transferred { host, port }));
                }
                Some(p @ Inbound::JoinGame(_)) => {
                    self.engine.handle(p);
                    self.on_join();
                    if let Some(p) = &self.client.plugins {
                        self.engine.plugin_joined(p);
                    }
                }
                Some(Inbound::SetCompression(t)) => {
                    // 1.8 play-state Set Compression: applies to the next frame both ways.
                    self.dec.set_compression(t);
                    self.encode_outbound()?;
                    self.enc.set_compression(t);
                }
                Some(Inbound::KeepAlive(id)) => {
                    // Vanilla answers a keep-alive on its network thread the moment it is
                    // read; confirms, pongs and the other replies wait for its game thread's
                    // next frame. So the answer goes ahead of the replies still pending from
                    // the packets before it.
                    let p = crate::common::Outbound::KeepAlive(id);
                    log::trace!(target: "ghast::packets", "t{} -> {p:?}", self.engine.tick_count());
                    V::write_play(&mut self.enc, &p, &mut self.wire)?;
                }
                Some(p) => self.engine.handle(p),
            }
        }
        Ok(None)
    }

    /// Play → configuration → play (1.20.2+ `start_configuration`): acknowledges, runs the
    /// configuration state (no ticks meanwhile, like vanilla without a level) and resumes play;
    /// the server then sends a new join game. Reads wait at most the read timeout each, like
    /// play; `shutdown` ends the session meanwhile, a kick or a close ends it as in play.
    async fn reconfigure_if_asked<B: Behavior, S: Future<Output = ()>>(
        &mut self,
        behavior: &mut B,
        mut shutdown: Pin<&mut S>,
    ) -> Result<Option<SessionEnd>, ClientError> {
        if !self.reconfigure {
            return Ok(None);
        }
        self.reconfigure = false;
        log::info!("[{}] server asked for reconfiguration", self.engine.name());
        self.encode_outbound()?;
        V::write_configuration_start_replies(&mut self.enc, &mut self.wire)?;
        V::write_configuration_acknowledged(&mut self.enc)?;
        if let Some(end) = self.flush_or_stop(shutdown.as_mut()).await? {
            return Ok(Some(end));
        }
        let play_filter = *self.dec.filter();
        self.dec.set_filter(PacketFilter::all());
        self.dec.set_detach_frames(true);
        let mut registries = Vec::new();
        let mut payloads = crate::plugin_channel::ConfigPayloads::default();
        let config = Box::pin(configure::<V, _, _, B>(
            self.client,
            behavior,
            &mut self.rd,
            &mut self.wr,
            &mut self.dec,
            &mut self.enc,
            &mut self.wire,
            &mut registries,
            &mut payloads,
            {
                let (packs, setup) = self.engine.pack_slot();
                (packs, setup, &mut self.pack_io)
            },
        ));
        let end = tokio::select! {
            r = config => Some(r),
            () = shutdown => None,
        };
        let Some(end) = end else {
            self.close().await;
            return Ok(Some(SessionEnd::Shutdown));
        };
        match end {
            // The login is long over: a kick or a close here ends the session as in play.
            Ok(ConfigEnd::Kicked(json)) => {
                let reason = chat_to_plain(&json);
                log::warn!("[{}] kicked: {reason}", self.engine.name());
                return Ok(Some(SessionEnd::Kicked { reason, json }));
            }
            Err(ClientError::LoginClosed) => return Ok(Some(SessionEnd::ServerClosed)),
            Ok(ConfigEnd::Transfer { host, port }) => {
                return Ok(Some(SessionEnd::Transferred { host, port }));
            }
            Ok(ConfigEnd::Play) => {}
            Err(e) => return Err(e),
        }
        self.dec.set_detach_frames(false);
        self.dec.rehome();
        if let Some(p) = &self.client.plugins {
            self.engine.plugin_configuration(p, payloads);
        }
        for raw in &registries {
            self.engine.sim.registry_data(raw);
        }
        V::configure_inventory(self.engine.inventory_mut(), &self.wire);
        V::feed_inventory_config(self.engine.inventory_mut(), &mut self.wire);
        self.engine.flush_packs();
        self.dec.set_filter(play_filter);
        self.engine.note_inbound(Instant::now().into_std());
        Ok(None)
    }

    /// Writes what is queued ([`flush`], at most the read timeout); a `shutdown` that completes
    /// while the write waits ends the session.
    async fn flush_or_stop<S: Future<Output = ()>>(
        &mut self,
        shutdown: Pin<&mut S>,
    ) -> Result<Option<SessionEnd>, ClientError> {
        // The write is polled first: when it does not wait, the shutdown is left for the loop.
        tokio::select! {
            biased;
            r = flush(&mut self.wr, &mut self.enc, self.read_timeout) => {
                r?;
                return Ok(None);
            }
            () = shutdown => {}
        }
        self.close().await;
        Ok(Some(SessionEnd::Shutdown))
    }

    /// Ends the connection the way a client that keeps reading does: half-close (FIN), then
    /// read and drop whatever the server still sends until it closes too (at most
    /// [`CLOSE_WAIT`]). Closing
    /// with unread bytes in the receive buffer makes the kernel answer with a reset, which the
    /// server logs as "Connection reset by peer" instead of a normal disconnect.
    async fn close(&mut self) {
        let _ = self.wr.shutdown().await;
        // On the heap: an array here would be part of the session future for its whole life.
        let mut buf = vec![0u8; 16 * 1024];
        let drain = async {
            loop {
                match self.rd.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        };
        let _ = tokio::time::timeout(CLOSE_WAIT, drain).await;
    }

    /// Reads if data is available right now; `None` if the read would wait.
    async fn read_ready(&mut self) -> Option<std::io::Result<usize>> {
        let mut fut = std::pin::pin!(read_more(&mut self.rd, &mut self.dec));
        std::future::poll_fn(|cx| {
            std::task::Poll::Ready(match fut.as_mut().poll(cx) {
                std::task::Poll::Ready(r) => Some(r),
                std::task::Poll::Pending => None,
            })
        })
        .await
    }

    async fn run<B: Behavior, S: Future<Output = ()>>(
        &mut self,
        behavior: &mut B,
        mut shutdown: Pin<&mut S>,
    ) -> Result<SessionEnd, ClientError> {
        let interests = self.engine.interests(behavior);
        let raw = self.engine.raw_packets(behavior);
        self.set_filter(interests, &raw);
        self.engine.note_inbound(Instant::now().into_std());
        // Frames that arrived together with login success.
        if let Some(end) = self.drain_inbound()? {
            return Ok(end);
        }
        if let Some(end) = self
            .reconfigure_if_asked(behavior, shutdown.as_mut())
            .await?
        {
            return Ok(end);
        }
        self.encode_outbound()?;
        if let Some(end) = self.flush_or_stop(shutdown.as_mut()).await? {
            return Ok(end);
        }

        let mut ticker = tokio::time::interval_at(Instant::now() + TICK, TICK);
        // After a stall the missed ticks are skipped, never caught up: a burst of movement
        // packets is what anti-cheat timer checks flag.
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            let keys = async {
                match self.keys_task.as_mut() {
                    Some(t) => t.await,
                    None => std::future::pending().await,
                }
            };
            let wake = tokio::select! {
                biased;
                () = shutdown.as_mut() => Wake::Shutdown,
                _ = ticker.tick() => Wake::Tick,
                r = read_more(&mut self.rd, &mut self.dec) => Wake::Read(r),
                k = keys => Wake::Keys(Box::new(k)),
                d = self.pack_io.next(), if self.pack_io.busy() => Wake::Pack(Box::new(d)),
            };
            match wake {
                Wake::Keys(k) => self.keys_done(*k),
                Wake::Pack(d) => {
                    if let Some(p) = self.engine.packs_mut().as_deref_mut() {
                        self.pack_io.finish(*d, p);
                    }
                    self.engine.flush_packs();
                    self.encode_outbound()?;
                    if let Some(end) = self.flush_or_stop(shutdown.as_mut()).await? {
                        return Ok(end);
                    }
                }
                Wake::Shutdown => {
                    self.encode_outbound()?;
                    // What a server that stopped reading does not take within this time is lost.
                    match flush(&mut self.wr, &mut self.enc, CLOSE_WAIT).await {
                        Ok(()) | Err(ClientError::Timeout(_)) => {}
                        Err(e) => return Err(e),
                    }
                    self.close().await;
                    return Ok(SessionEnd::Shutdown);
                }
                Wake::Read(r) => {
                    if r? == 0 {
                        return Ok(SessionEnd::ServerClosed);
                    }
                    let now = Instant::now().into_std();
                    self.engine.note_inbound(now);
                    if let Some(end) = self.drain_inbound()? {
                        return Ok(end);
                    }
                    if let Some(end) = self
                        .reconfigure_if_asked(behavior, shutdown.as_mut())
                        .await?
                    {
                        return Ok(end);
                    }
                    // Replies (keep-alive, teleport, confirms) go out right away, like
                    // vanilla's per-frame packet handling.
                    self.encode_outbound()?;
                    if let Some(end) = self.flush_or_stop(shutdown.as_mut()).await? {
                        return Ok(end);
                    }
                }
                Wake::Tick => {
                    // Apply what arrived since the last read first (inbound before the tick),
                    // without waiting for more.
                    for _ in 0..64 {
                        match self.read_ready().await {
                            None => break,
                            Some(r) => {
                                if r? == 0 {
                                    return Ok(SessionEnd::ServerClosed);
                                }
                                self.engine.note_inbound(Instant::now().into_std());
                                if let Some(end) = self.drain_inbound()? {
                                    return Ok(end);
                                }
                                if let Some(end) = self
                                    .reconfigure_if_asked(behavior, shutdown.as_mut())
                                    .await?
                                {
                                    return Ok(end);
                                }
                            }
                        }
                    }
                    let now = Instant::now().into_std();
                    if let Some(last) = self.engine.last_inbound()
                        && now.saturating_duration_since(last) > self.read_timeout
                    {
                        return Err(ClientError::Timeout("no data from the server"));
                    }
                    self.maybe_refresh_keys();
                    {
                        // Dialog commands are checked against the server's command tree.
                        let wire = std::cell::RefCell::new(&mut self.wire);
                        let check = |c: &str| V::check_command(&mut wire.borrow_mut(), c);
                        self.engine.tick_with(behavior, now, &check);
                    }
                    // The tick may start reading more packets (1.12.2 / 1.16.5: a jump press
                    // with an elytra on asks for our entity data, where a 1.12.2 server answers
                    // the glide request with flag 7): the filter changes before the next read,
                    // or the answer to this tick's packets is dropped by the old one.
                    self.refilter_if_dirty();
                    self.encode_outbound()?;
                    if let Some(end) = self.flush_or_stop(shutdown.as_mut()).await? {
                        return Ok(end);
                    }
                    if let Some(reason) = self.engine.quit_requested() {
                        let reason = reason.to_owned();
                        self.close().await;
                        return Ok(SessionEnd::Quit(reason));
                    }
                    let interests = self.engine.interests(behavior);
                    let raw = self.engine.raw_packets(behavior);
                    if interests != self.interests || *raw != *self.raw_ids {
                        self.set_filter(interests, &raw);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server behind the proxy can send the bot on to what the proxy reaches, not to the bot's
    /// own network; without a proxy, or from a server reached directly, every target is fine.
    #[test]
    fn a_transfer_does_not_leave_the_proxy() {
        use ghast_auth::connect::ProxyPolicy;
        let at = |s: &str| TargetAddr::parse_with_default_port(s, 25565).unwrap();
        let (public, other) = (at("mc.example.net"), at("lobby.example.net:25570"));
        let (lan, this) = (at("192.168.1.1:80"), at("localhost."));
        let proxied = Connector::new()
            .with_policy(ProxyPolicy::RequireProxyExceptLocal)
            .with_proxy("socks5h://127.0.0.1:1080".parse().unwrap());
        for (from, to, leaves) in [
            (&public, &other, false),
            (&public, &lan, true),
            (&public, &this, true),
            (&lan, &public, false),
            (&lan, &this, false),
        ] {
            assert_eq!(leaves_the_proxy(&proxied, from, to), leaves, "{from} {to}");
            assert!(!leaves_the_proxy(&Connector::new(), from, to));
        }
    }

    /// The interests map to the tracker configuration (none without `ENTITIES`).
    #[test]
    fn entity_config_follows_the_interests() {
        let caps = GameVersion::V26_2.caps();
        assert_eq!(entity_config(Interests::PLAYER_LIST, caps), None);
        let c = entity_config(Interests::ENTITIES, caps).unwrap();
        assert!(c.metadata && !c.player_list && c.player_names && !c.skins);
        let c = entity_config(
            Interests::ENTITIES | Interests::PLAYER_LIST | Interests::PLAYER_SKINS,
            caps,
        )
        .unwrap();
        assert!(c.player_list && c.skins);
        // Lean tracking: the tracker without the generic store; with ENTITIES it is kept.
        let c = entity_config(Interests::ENTITY_TRACKING, caps).unwrap();
        assert!(!c.metadata && c.reads_tab_list());
        assert!(
            entity_config(Interests::ENTITIES | Interests::ENTITY_TRACKING, caps)
                .unwrap()
                .metadata
        );
        // Versions whose client does not push the player: no tab list without PLAYER_LIST.
        let old = GameVersion::V1_8_9.caps();
        let c = entity_config(Interests::ENTITIES, old).unwrap();
        assert!(!c.reads_tab_list());
        // Other entities' equipment and effects only with ENTITY_EQUIPMENT, on top of either
        // tracking flag.
        for v in [
            GameVersion::V1_8_9,
            GameVersion::V1_16_5,
            GameVersion::V26_2,
        ] {
            let caps = v.caps();
            let c = entity_config(Interests::ENTITIES, caps).unwrap();
            assert!(!c.equipment && !c.effects, "{v:?}");
            for base in [Interests::ENTITIES, Interests::ENTITY_TRACKING] {
                let c = entity_config(base | Interests::ENTITY_EQUIPMENT, caps).unwrap();
                assert!(c.equipment && c.effects, "{v:?}");
            }
        }
        assert_eq!(entity_config(Interests::ENTITY_EQUIPMENT, caps), None);
        // Item data and maximum health only when asked for.
        let c = entity_config(Interests::ENTITIES, caps).unwrap();
        assert!(!c.item_data && !c.max_health);
        let c = entity_config(Interests::ENTITIES | Interests::ENTITY_DETAILS, caps).unwrap();
        assert!(c.item_data && c.max_health && !c.equipment);
        assert_eq!(entity_config(Interests::ENTITY_DETAILS, caps), None);
    }

    /// The equipment and effect packets of other entities pass the filter only with
    /// `Interests::ENTITY_EQUIPMENT` (26.x: also without it, for the types a click reads).
    #[test]
    fn equipment_packets_follow_the_interest() {
        use crate::sim::Sim;
        fn check(mut sim: impl Sim, v: GameVersion, ids: &[&[i32]], kept_without: bool) {
            let caps = v.caps();
            for (interests, want) in [
                (Interests::ENTITIES, kept_without),
                (Interests::ENTITY_TRACKING, kept_without),
                (Interests::ENTITIES | Interests::ENTITY_EQUIPMENT, true),
                (
                    Interests::ENTITY_TRACKING | Interests::ENTITY_EQUIPMENT,
                    true,
                ),
            ] {
                sim.set_entities(entity_config(interests, caps));
                let passed = sim.entity_packet_ids();
                for id in ids.iter().copied().flatten() {
                    assert_eq!(passed.contains(id), want, "{v:?} {interests:?} 0x{id:02x}");
                }
            }
        }
        #[cfg(feature = "v1_8")]
        check(
            crate::sim::Sim18::new(),
            GameVersion::V1_8_9,
            &[
                ghast_entity::v1_8::EQUIPMENT_IDS,
                ghast_entity::v1_8::EFFECT_IDS,
            ],
            false,
        );
        #[cfg(feature = "v1_12_2")]
        check(
            crate::sim::Sim12::new(),
            GameVersion::V1_12_2,
            &[
                ghast_entity::v1_12::EQUIPMENT_IDS,
                ghast_entity::v1_12::EFFECT_IDS,
            ],
            false,
        );
        #[cfg(feature = "v1_16_5")]
        check(
            crate::sim::Sim16::new(),
            GameVersion::V1_16_5,
            &[
                ghast_entity::v1_16_5::EQUIPMENT_IDS,
                ghast_entity::v1_16_5::EFFECT_IDS,
            ],
            false,
        );
        #[cfg(feature = "v26_1")]
        check(
            crate::sim::Sim26::test_overworld(),
            GameVersion::V26_1,
            &[
                ghast_entity::v26_1::EQUIPMENT_IDS,
                ghast_entity::v26_1::EFFECT_IDS,
            ],
            true,
        );
        #[cfg(feature = "v26_2")]
        check(
            crate::sim::Sim262::test_overworld(),
            GameVersion::V26_2,
            &[
                ghast_entity::v26_2::EQUIPMENT_IDS,
                ghast_entity::v26_2::EFFECT_IDS,
            ],
            true,
        );
        #[cfg(feature = "v26_3")]
        check(
            crate::sim::Sim263::test_overworld(),
            GameVersion::V26_3,
            &[
                ghast_entity::v26_3::EQUIPMENT_IDS,
                ghast_entity::v26_3::EFFECT_IDS,
            ],
            true,
        );
        #[cfg(feature = "v26_4")]
        check(
            crate::sim::Sim264::test_overworld(),
            GameVersion::V26_4,
            &[
                ghast_entity::v26_4::EQUIPMENT_IDS,
                ghast_entity::v26_4::EFFECT_IDS,
            ],
            true,
        );
    }

    /// The tab-list packets pass the filter with `Interests::ENTITIES` alone only where the
    /// sim uses them (client-side pushes: 1.12.2, 26.1+); with `PLAYER_LIST` everywhere.
    #[test]
    fn tab_list_packets_follow_the_version() {
        use crate::sim::Sim;
        fn check(mut sim: impl Sim, v: GameVersion, ids: &[i32]) {
            let caps = v.caps();
            for (interests, want) in [
                (Interests::ENTITIES, caps.client_entity_push),
                (Interests::ENTITY_TRACKING, caps.client_entity_push),
                (Interests::ENTITIES | Interests::PLAYER_LIST, true),
            ] {
                sim.set_entities(entity_config(interests, caps));
                let passed = sim.entity_packet_ids();
                for id in ids {
                    assert_eq!(passed.contains(id), want, "{v:?} {interests:?} 0x{id:02x}");
                }
            }
        }
        #[cfg(feature = "v1_8")]
        check(
            crate::sim::Sim18::new(),
            GameVersion::V1_8_9,
            ghast_entity::v1_8::PLAYER_LIST_IDS,
        );
        #[cfg(feature = "v1_12_2")]
        check(
            crate::sim::Sim12::new(),
            GameVersion::V1_12_2,
            ghast_entity::v1_12::PLAYER_LIST_IDS,
        );
        #[cfg(feature = "v1_16_5")]
        check(
            crate::sim::Sim16::new(),
            GameVersion::V1_16_5,
            ghast_entity::v1_16_5::PLAYER_LIST_IDS,
        );
        #[cfg(feature = "v26_1")]
        check(
            crate::sim::Sim26::test_overworld(),
            GameVersion::V26_1,
            ghast_entity::v26_1::PLAYER_LIST_IDS,
        );
        #[cfg(feature = "v26_2")]
        check(
            crate::sim::Sim262::test_overworld(),
            GameVersion::V26_2,
            ghast_entity::v26_2::PLAYER_LIST_IDS,
        );
        #[cfg(feature = "v26_3")]
        check(
            crate::sim::Sim263::test_overworld(),
            GameVersion::V26_3,
            ghast_entity::v26_3::PLAYER_LIST_IDS,
        );
        #[cfg(feature = "v26_4")]
        check(
            crate::sim::Sim264::test_overworld(),
            GameVersion::V26_4,
            ghast_entity::v26_4::PLAYER_LIST_IDS,
        );
    }
}

/// The session future is allocated per bot for its whole life: beyond the session's state
/// (`Play`) it must stay small (a stack array or a long-dead local there costs every bot).
#[cfg(all(test, feature = "v26_2"))]
mod future_size {
    use super::*;

    fn size_of_output<Fut>(_: impl FnOnce() -> Fut) -> usize {
        std::mem::size_of::<Fut>()
    }

    #[test]
    fn the_session_future_holds_little_beyond_the_session_state() {
        type V = ghast_protocol::v26_2::V26_2;
        type P<'a> = Play<'a, V, tokio::net::tcp::OwnedReadHalf, tokio::net::tcp::OwnedWriteHalf>;
        let client = Client::new(
            TargetAddr::new("localhost", 25565).unwrap(),
            GameVersion::V26_2,
            Account::offline("probe").unwrap(),
        );
        let mut idle = crate::engine::Idle;
        let session = std::mem::size_of_val(&client.run_until(&mut idle, std::future::pending()));
        let play = std::mem::size_of::<P<'static>>();
        // Only the type is looked at: the closure never runs.
        #[allow(unreachable_code, clippy::diverging_sub_expression)]
        let run = size_of_output(|| {
            let p: &mut P<'_> = unreachable!();
            p.run(&mut idle, std::pin::pin!(std::future::pending::<()>()))
        });
        assert!(
            session < play + 6 * 1024,
            "session {session} B, play state {play} B"
        );
        assert!(run < 2 * 1024, "Play::run {run} B");
    }
}
