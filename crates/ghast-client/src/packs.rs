//! Server resource packs: what the client answers when a server offers a pack, when, and
//! (with the `resource-pack-download` feature) the download itself.
//!
//! Some servers kick a player that does not take their pack. By default the client reports a
//! pack the server requires as accepted, downloaded and loaded in the same instant and declines
//! the others, downloading nothing ([`ResourcePackPolicy::AcceptRequired`]). The choice is
//! [`crate::Client::resource_packs`]; the timing of the answers ([`PackTiming`]) is
//! [`crate::Client::resource_pack_timing`]; every offer, removal and answer reaches the behaviour
//! as a [`ResourcePackEvent`] ([`crate::TickEvents::resource_packs`]).
//!
//! What the vanilla client does, per version:
//! - **26.x** (`ClientCommonPacketListenerImpl.handleResourcePackPush`, `ServerPackManager`,
//!   `DownloadedPackSource`): a URL that is not `http` / `https` is answered "invalid URL";
//!   otherwise "accepted" at once, "downloaded" when the download batch ended, "loaded" when the
//!   resource reload that follows ended. Several packs at once; a pack the server removes
//!   (`remove_resource_pack`) or replaces (same id) before it loaded gets no final answer; a
//!   failed download fails that pack and discards the other packs that were not loaded yet.
//!   The packs live on through a reconfiguration; a disconnect or a transfer drops them
//!   silently.
//! - **1.8 – 1.16** (`ClientPlayNetworkHandler.onResourcePackSend`): no pack id and no
//!   "required" flag; one pack at a time (a new accepted pack cancels the one still loading,
//!   which is answered "failed download"); "accepted", then "loaded" or "failed download" (no
//!   "downloaded" status). A `level://` pack (a world save's) and, on 1.12+, a URL the client's
//!   check rejects are answered "failed download" whatever the policy.

use std::collections::VecDeque;
use std::fmt;
use std::ops::RangeInclusive;
use std::sync::Arc;

use uuid::Uuid;

use crate::version::GameVersion;

#[cfg(feature = "resource-pack-download")]
mod download;
#[cfg(feature = "resource-pack-download")]
pub(crate) use download::{Batch, BatchResult, DownloadCtx, Job};
#[cfg(feature = "resource-pack-download")]
pub use download::{JavaVersionError, PackDownload};

/// A resource pack the server offers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResourcePackOffer {
    /// The pack id (26.x; `None` on 1.8 – 1.16, whose packs have none).
    pub id: Option<Uuid>,
    /// The download URL.
    pub url: String,
    /// The SHA-1 the server announced (40 hex digits, or anything else: then nothing is
    /// checked), as sent.
    pub hash: String,
    /// The server requires the pack (26.x: it usually disconnects a client that declines);
    /// `None` on 1.8 – 1.16, whose packets carry no such flag.
    pub required: Option<bool>,
    /// The server's prompt text (26.x, plain text), if any.
    pub prompt: Option<String>,
    /// The vanilla client accepts the URL (26.x: an `http` / `https` URL; 1.12 – 1.16 its URL
    /// check; never a `level://` world pack). When `false` the client answers "invalid URL"
    /// (26.x) or "failed download" (1.8 – 1.16) and the policy is not asked.
    pub valid_url: bool,
}

/// What the client does with an offered pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PackDecision {
    /// Take the pack: answered accepted, then (downloaded and) loaded.
    Accept,
    /// Decline the pack: answered declined (a server that requires the pack then usually
    /// disconnects the client).
    Decline,
}

/// The closure of [`ResourcePackPolicy::Custom`].
pub type PackDecideFn = dyn Fn(&ResourcePackOffer) -> PackDecision + Send + Sync;

/// Which server resource packs the client takes ([`crate::Client::resource_packs`]).
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum ResourcePackPolicy {
    /// Decline every pack (the vanilla client with the server's packs disabled; for a required
    /// pack it would ask and disconnect on "no").
    DeclineAll,
    /// Take the packs the server requires, decline the optional ones (the default). 1.8 – 1.16
    /// packs cannot say: they are taken.
    #[default]
    AcceptRequired,
    /// Take every pack (the vanilla client with the server's packs enabled).
    AcceptAll,
    /// Decide per offer.
    Custom(Arc<PackDecideFn>),
}

impl ResourcePackPolicy {
    /// A [`ResourcePackPolicy::Custom`] from a closure.
    ///
    /// ```
    /// use ghast_client::packs::{PackDecision, ResourcePackPolicy};
    ///
    /// // Take only the packs of one host.
    /// let policy = ResourcePackPolicy::custom(|offer| {
    ///     if offer.url.starts_with("https://packs.example.com/") {
    ///         PackDecision::Accept
    ///     } else {
    ///         PackDecision::Decline
    ///     }
    /// });
    /// # let _ = policy;
    /// ```
    pub fn custom(f: impl Fn(&ResourcePackOffer) -> PackDecision + Send + Sync + 'static) -> Self {
        Self::Custom(Arc::new(f))
    }

    /// The decision for `offer`.
    #[must_use]
    pub fn decide(&self, offer: &ResourcePackOffer) -> PackDecision {
        let accept = match self {
            Self::DeclineAll => false,
            Self::AcceptRequired => offer.required != Some(false),
            Self::AcceptAll => true,
            Self::Custom(f) => return f(offer),
        };
        if accept {
            PackDecision::Accept
        } else {
            PackDecision::Decline
        }
    }
}

impl fmt::Debug for ResourcePackPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeclineAll => f.write_str("DeclineAll"),
            Self::AcceptRequired => f.write_str("AcceptRequired"),
            Self::AcceptAll => f.write_str("AcceptAll"),
            Self::Custom(_) => f.write_str("Custom(..)"),
        }
    }
}

/// A status the client sends for a pack (`ServerboundResourcePackPacket.Action`; 1.8 – 1.16
/// know only the first four).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PackStatus {
    /// The pack loaded (wire 0).
    Loaded,
    /// The client declined the pack (1).
    Declined,
    /// The download failed (2; 1.8 – 1.16 also for a URL the client rejects).
    FailedDownload,
    /// The client accepted the pack (3).
    Accepted,
    /// The download ended (4, 26.x).
    Downloaded,
    /// The URL is not `http` / `https` (5, 26.x).
    InvalidUrl,
    /// The resource reload failed (6, 26.x).
    FailedReload,
    /// The pack was dropped because another download failed (7, 26.x).
    Discarded,
}

impl PackStatus {
    /// The status's number on the wire.
    #[must_use]
    pub const fn wire(self) -> i32 {
        match self {
            Self::Loaded => 0,
            Self::Declined => 1,
            Self::FailedDownload => 2,
            Self::Accepted => 3,
            Self::Downloaded => 4,
            Self::InvalidUrl => 5,
            Self::FailedReload => 6,
            Self::Discarded => 7,
        }
    }
}

/// A resource pack event ([`crate::TickEvents::resource_packs`]). Offers in the configuration
/// state (26.x) are delivered with the first tick.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourcePackEvent {
    /// The server offered a pack.
    Offered {
        /// The offer's number in this session, from 0 (the other events name it).
        offer: u32,
        /// The offer.
        pack: Box<ResourcePackOffer>,
        /// The policy's decision; `None` when the URL was rejected first.
        decision: Option<PackDecision>,
    },
    /// The server removed one pack (by id) or all of them (`None`; 26.x).
    Removed(Option<Uuid>),
    /// The client sent a status for an offer.
    Sent {
        /// The offer's number.
        offer: u32,
        /// The pack id (26.x).
        id: Option<Uuid>,
        /// What was sent.
        status: PackStatus,
    },
    /// A real download ended (feature `resource-pack-download`).
    Fetched {
        /// The offer's number.
        offer: u32,
        /// Bytes received.
        size: u64,
        /// SHA-1 of the body.
        sha1: [u8; 20],
        /// Where the body was saved (`PackDownload::save_to`), if it was.
        saved: Option<std::path::PathBuf>,
    },
    /// A real download failed (feature `resource-pack-download`). The server may still hear
    /// "loaded": the 1.8 – 1.12 client does not notice an HTTP error (a 404) or a redirect to
    /// another protocol, nor 1.8 a URL it cannot open.
    FetchFailed {
        /// The offer's number.
        offer: u32,
        /// Why.
        reason: String,
    },
}

/// When the client sends its answers, in client ticks (50 ms; in the configuration state the
/// same span of time), each a range `min..=max` drawn per pack (or per download batch / reload,
/// like the vanilla steps they stand for). The default is all zero: every answer in the
/// instant the offer arrives, which a server can tell from a real client.
///
/// - `answer`: offer → accepted / declined (a player clicking the prompt; vanilla answers at
///   once when the server's packs are enabled or disabled in its server entry).
/// - `download`: accepted → downloaded, when nothing is really downloaded (with
///   `PackDownload` on, feature `resource-pack-download`, the real download decides).
/// - `load`: downloaded → loaded (the resource reload; vanilla needs a second or more).
///
/// ```
/// use ghast_client::packs::PackTiming;
///
/// // About a second to download, two to three to load.
/// let timing = PackTiming::new().download(16..=24).load(40..=60);
/// # let _ = timing;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PackTiming {
    answer: (u32, u32),
    download: (u32, u32),
    load: (u32, u32),
}

impl PackTiming {
    /// All zero (the default).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            answer: (0, 0),
            download: (0, 0),
            load: (0, 0),
        }
    }

    /// Ticks from the offer to the accepted / declined answer.
    #[must_use]
    pub fn answer(mut self, ticks: RangeInclusive<u32>) -> Self {
        self.answer = range(ticks);
        self
    }

    /// Ticks from accepted to downloaded (without a real download).
    #[must_use]
    pub fn download(mut self, ticks: RangeInclusive<u32>) -> Self {
        self.download = range(ticks);
        self
    }

    /// Ticks from downloaded to loaded.
    #[must_use]
    pub fn load(mut self, ticks: RangeInclusive<u32>) -> Self {
        self.load = range(ticks);
        self
    }

    /// The answer range.
    #[must_use]
    pub fn answer_ticks(&self) -> RangeInclusive<u32> {
        self.answer.0..=self.answer.1
    }

    /// The download range.
    #[must_use]
    pub fn download_ticks(&self) -> RangeInclusive<u32> {
        self.download.0..=self.download.1
    }

    /// The load range.
    #[must_use]
    pub fn load_ticks(&self) -> RangeInclusive<u32> {
        self.load.0..=self.load.1
    }
}

fn range(r: RangeInclusive<u32>) -> (u32, u32) {
    let (a, b) = r.into_inner();
    (a.min(b), a.max(b))
}

/// The pack options of a [`crate::Client`] (cheap to clone).
#[derive(Debug, Clone, Default)]
pub(crate) struct PackConfig {
    pub(crate) policy: ResourcePackPolicy,
    pub(crate) timing: PackTiming,
    #[cfg(feature = "resource-pack-download")]
    pub(crate) download: Option<PackDownload>,
}

impl crate::Client {
    /// Which server resource packs the client takes (default
    /// [`ResourcePackPolicy::AcceptRequired`]): on every version, in the configuration state
    /// (26.x) and in play. See [`crate::packs`].
    ///
    /// ```no_run
    /// # use ghast_client::{Account, Client, GameVersion};
    /// use ghast_client::packs::ResourcePackPolicy;
    /// # fn f(client: Client) {
    /// let client = client.resource_packs(ResourcePackPolicy::AcceptAll);
    /// # }
    /// ```
    #[must_use]
    pub fn resource_packs(mut self, policy: ResourcePackPolicy) -> Self {
        Arc::make_mut(&mut self.packs).policy = policy;
        self
    }

    /// When the pack answers go out ([`PackTiming`]; default: all at once, the wire of a
    /// client that loads nothing).
    #[must_use]
    pub fn resource_pack_timing(mut self, timing: PackTiming) -> Self {
        Arc::make_mut(&mut self.packs).timing = timing;
        self
    }

    /// Download the packs the client takes (off by default; feature
    /// `resource-pack-download`): through the [`crate::Client::connector`]'s SOCKS5 proxy
    /// when its policy routes the pack's host there (with remote DNS; a host the policy does
    /// not allow fails the download, the client never goes direct instead), with the vanilla
    /// client's request headers, size cap and SHA-1 check. "Downloaded" is sent when the
    /// download really ended, "loaded" after the [`PackTiming::load`] delay.
    #[cfg(feature = "resource-pack-download")]
    #[must_use]
    pub fn download_resource_packs(mut self, download: Option<PackDownload>) -> Self {
        Arc::make_mut(&mut self.packs).download = download;
        self
    }
}

/// What a version's client does with packs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PackFacts {
    /// 1.8 – 1.16: one pack at a time, no ids, no "downloaded" status.
    pub(crate) legacy: bool,
    /// The version (download headers and limits).
    pub(crate) version: GameVersion,
}

impl PackFacts {
    pub(crate) const fn of(version: GameVersion) -> Self {
        let legacy = matches!(
            version,
            GameVersion::V1_8_9
                | GameVersion::V1_12_1
                | GameVersion::V1_12_2
                | GameVersion::V1_16_2
                | GameVersion::V1_16_3
                | GameVersion::V1_16_5
        );
        Self { legacy, version }
    }
}

/// Builds a 1.8 – 1.16 status packet: (the offer's hash, the status number).
pub(crate) type LegacyAnswerFn = fn(&str, i32) -> Option<ghast_protocol::RawPacket>;

/// Everything a session's pack manager needs, fixed for the session.
#[derive(Clone)]
pub(crate) struct PackSetup {
    pub(crate) config: Arc<PackConfig>,
    pub(crate) facts: PackFacts,
    /// 1.8 – 1.16: the version's status packet.
    pub(crate) legacy_answer: Option<LegacyAnswerFn>,
}

impl fmt::Debug for PackSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PackSetup")
            .field("config", &self.config)
            .field("facts", &self.facts)
            .finish_non_exhaustive()
    }
}

impl Default for PackSetup {
    fn default() -> Self {
        Self {
            config: Arc::default(),
            facts: PackFacts::of(GameVersion::V26_1),
            legacy_answer: None,
        }
    }
}

/// Which pack a status is for on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PackKey {
    /// 26.x: the pack id.
    Id(Uuid),
    /// 1.8 – 1.16: the offer's hash (1.8 echoes it).
    Legacy(Box<str>),
}

/// Why a pack left (vanilla `ServerPackManager.RemovalReason`, plus the 1.8 – 1.16 cancel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    DownloadFailed,
    Declined,
    Discarded,
    ServerRemoved,
    ServerReplaced,
    /// 1.8 – 1.16: a newer accepted pack cancelled this one's download.
    Cancelled,
}

impl Removal {
    const fn answer(self) -> Option<PackStatus> {
        match self {
            Self::DownloadFailed | Self::Cancelled => Some(PackStatus::FailedDownload),
            Self::Declined => Some(PackStatus::Declined),
            Self::Discarded => Some(PackStatus::Discarded),
            Self::ServerRemoved | Self::ServerReplaced => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Download {
    Requested,
    Pending,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Activation {
    Inactive,
    Pending,
    Active,
}

#[derive(Debug)]
struct Pack {
    offer: u32,
    key: PackKey,
    #[cfg_attr(not(feature = "resource-pack-download"), allow(dead_code))]
    url: Box<str>,
    /// The announced SHA-1 when it is 40 hex digits.
    #[cfg_attr(not(feature = "resource-pack-download"), allow(dead_code))]
    hash: Option<[u8; 20]>,
    removal: Option<Removal>,
    download: Download,
    activation: Activation,
    accepted: bool,
    /// A delayed answer: (due clock, accept).
    decide: Option<(u64, bool)>,
    /// The pending reload loads (or keeps) this pack (vanilla's `packsToLoad`).
    reload_load: bool,
    /// The pending reload unloads this pack (`packsToUnload`).
    reload_unload: bool,
}

impl Pack {
    fn removed(&self) -> bool {
        self.removal.is_some()
    }

    fn remove(&mut self, why: Removal) {
        if self.removal.is_none() {
            self.removal = Some(why);
        }
    }
}

/// Most packs a session keeps (vanilla has no cap). An offer the policy takes while this many
/// packs are live is answered "declined" and not kept: every reload reports each kept pack
/// "loaded" again (like vanilla), so the cap bounds the answers and the work per offer.
pub(crate) const MAX_PACKS: usize = 64;

/// Most resource pack events kept until the behaviour sees them (here, in the 26.x
/// configuration state, and between two behaviour ticks); later ones are counted as dropped.
pub(crate) const MAX_PENDING_PACKS: usize = 64;

/// A status to send: (offer, which pack, status).
pub(crate) type Answer = (u32, PackKey, PackStatus);

/// The session's server packs: vanilla's `ServerPackManager` state machine driven by a clock
/// of client ticks (the engine's ticks in play, elapsed time in the configuration state).
/// Deterministic: downloads are simulated unless a real download is on, whose results come
/// back through [`ServerPacks::batch_done`].
#[derive(Debug)]
pub(crate) struct ServerPacks {
    setup: PackSetup,
    clock: u64,
    offers: u32,
    rng: u64,
    packs: Vec<Pack>,
    /// Simulated download batches, run one after another like vanilla's download queue: (due,
    /// offers).
    batches: VecDeque<(u64, Vec<u32>)>,
    /// The pending resource reload's due clock (its packs carry `reload_load` /
    /// `reload_unload`).
    reload: Option<u64>,
    dirty: bool,
    /// The earliest timer, `None` when nothing waits.
    next: Option<u64>,
    /// Statuses to send, in order.
    pub(crate) answers: Vec<Answer>,
    /// Events for the behaviour, in order (at most [`MAX_PENDING_PACKS`]).
    pub(crate) events: Vec<ResourcePackEvent>,
    /// Events dropped because [`MAX_PENDING_PACKS`] were waiting (taken by the engine).
    pub(crate) events_dropped: usize,
    /// Real download batches to start.
    #[cfg(feature = "resource-pack-download")]
    jobs: Vec<Vec<Job>>,
    /// Offers whose real download is no longer wanted (cancelled, removed or replaced while
    /// downloading): [`PackIo`] stops them.
    #[cfg(feature = "resource-pack-download")]
    cancelled: Vec<u32>,
}

impl ServerPacks {
    pub(crate) fn new(setup: &PackSetup) -> Box<Self> {
        Box::new(Self {
            setup: setup.clone(),
            clock: 0,
            offers: 0,
            rng: 0x9e37_79b9_7f4a_7c15,
            packs: Vec::new(),
            batches: VecDeque::new(),
            reload: None,
            dirty: false,
            next: None,
            answers: Vec::new(),
            events: Vec::new(),
            events_dropped: 0,
            #[cfg(feature = "resource-pack-download")]
            jobs: Vec::new(),
            #[cfg(feature = "resource-pack-download")]
            cancelled: Vec::new(),
        })
    }

    pub(crate) fn setup(&self) -> &PackSetup {
        &self.setup
    }

    /// The clock (ticks counted while a timer waits).
    pub(crate) fn clock(&self) -> u64 {
        self.clock
    }

    /// The earliest timer.
    pub(crate) fn next_due(&self) -> Option<u64> {
        self.next
    }

    /// `ticks` client ticks passed: fires what is due.
    pub(crate) fn advance(&mut self, ticks: u64) {
        self.clock += ticks;
        if self.next.is_some_and(|d| d <= self.clock) {
            self.run();
        }
    }

    fn real_download(&self) -> bool {
        #[cfg(feature = "resource-pack-download")]
        {
            self.setup.config.download.is_some()
        }
        #[cfg(not(feature = "resource-pack-download"))]
        {
            false
        }
    }

    /// Ticks drawn from `(min, max)` (a small deterministic generator: splitmix64).
    fn draw(&mut self, (lo, hi): (u32, u32)) -> u64 {
        if hi <= lo {
            return u64::from(lo);
        }
        self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        u64::from(lo) + z % (u64::from(hi - lo) + 1)
    }

    fn answer(&mut self, offer: u32, key: PackKey, status: PackStatus) {
        let id = match &key {
            PackKey::Id(id) => Some(*id),
            PackKey::Legacy(_) => None,
        };
        self.answers.push((offer, key, status));
        self.event(ResourcePackEvent::Sent { offer, id, status });
    }

    /// Keeps `e` for the behaviour, or counts it as dropped when the list is full.
    fn event(&mut self, e: ResourcePackEvent) {
        if self.events.len() < MAX_PENDING_PACKS {
            self.events.push(e);
        } else {
            self.events_dropped += 1;
        }
    }

    /// The server offered a pack (`add_resource_pack` / `resource_pack_send`).
    pub(crate) fn offer(&mut self, offer: ResourcePackOffer) {
        let n = self.offers;
        self.offers = self.offers.wrapping_add(1);
        let key = match offer.id {
            Some(id) if !self.setup.facts.legacy => PackKey::Id(id),
            _ => PackKey::Legacy(truncate_hash(&offer.hash)),
        };
        let mut decision = offer
            .valid_url
            .then(|| self.setup.config.policy.decide(&offer));
        // The session's cap: a pack over it is declined and not kept (a replacement takes its
        // predecessor's place).
        let full = decision.is_some() && {
            let live = self
                .packs
                .iter()
                .filter(|p| !p.removed() && p.key != key)
                .count();
            live >= MAX_PACKS
        };
        if full {
            log::debug!("resource pack {n} declined: {MAX_PACKS} packs are live");
            decision = Some(PackDecision::Decline);
        }
        let url: Box<str> = offer.url.as_str().into();
        let hash = sha1_hex(&offer.hash, self.hash_any_case());
        self.event(ResourcePackEvent::Offered {
            offer: n,
            pack: Box::new(offer),
            decision,
        });
        let Some(decision) = decision else {
            let status = if self.setup.facts.legacy {
                PackStatus::FailedDownload
            } else {
                PackStatus::InvalidUrl
            };
            self.answer(n, key, status);
            return;
        };
        let accept = decision == PackDecision::Accept;
        let delay = if full {
            0
        } else {
            self.draw(self.setup.config.timing.answer)
        };
        if delay == 0 && !accept {
            // Vanilla's push with the server's packs disabled: declined at once, nothing kept.
            self.answer(n, key, PackStatus::Declined);
            return;
        }
        if let PackKey::Id(id) = key {
            for p in &mut self.packs {
                if p.key == PackKey::Id(id) {
                    p.remove(Removal::ServerReplaced);
                }
            }
        }
        self.packs.push(Pack {
            offer: n,
            key,
            url,
            hash,
            removal: None,
            download: Download::Requested,
            activation: Activation::Inactive,
            accepted: false,
            decide: (delay > 0).then_some((self.clock + delay, accept)),
            reload_load: false,
            reload_unload: false,
        });
        if delay == 0 {
            self.accept(self.packs.len() - 1);
        }
        self.dirty = true;
        self.run();
    }

    /// 1.12+ and 26.x take an upper-case hash; 1.8.9 only lower case.
    fn hash_any_case(&self) -> bool {
        self.setup.facts.version != GameVersion::V1_8_9
    }

    fn accept(&mut self, i: usize) {
        let (offer, key) = (self.packs[i].offer, self.packs[i].key.clone());
        self.answer(offer, key, PackStatus::Accepted);
        self.packs[i].accepted = true;
        if self.setup.facts.legacy {
            // `ResourcePackLoader.clear`: the previous pack's download is cancelled (its
            // callback answers "failed download"; the download stops at once); a loaded one is
            // unloaded silently.
            let mut cancelled = Vec::new();
            for (j, p) in self.packs.iter_mut().enumerate() {
                if j == i || p.removed() || !p.accepted {
                    continue;
                }
                if p.activation == Activation::Inactive {
                    p.remove(Removal::Cancelled);
                    cancelled.push((p.offer, None));
                } else {
                    // Loaded, or loading (the cancel fails its future at once): it leaves with
                    // the next reload, silently.
                    if p.activation == Activation::Pending {
                        cancelled.push((p.offer, Some(p.key.clone())));
                    }
                    p.remove(Removal::ServerReplaced);
                }
            }
            if !cancelled.is_empty() {
                self.batches.retain_mut(|(_, b)| {
                    b.retain(|o| !cancelled.iter().any(|c| c.0 == *o));
                    !b.is_empty()
                });
                for (offer, key) in cancelled {
                    if let Some(key) = key {
                        self.answer(offer, key, PackStatus::FailedDownload);
                    }
                }
            }
        }
    }

    /// The server removed a pack (`None`: all of them; 26.x `remove_resource_pack`).
    pub(crate) fn pop(&mut self, id: Option<Uuid>) {
        self.event(ResourcePackEvent::Removed(id));
        match id {
            Some(id) => {
                if let Some(p) = self
                    .packs
                    .iter_mut()
                    .find(|p| !p.removed() && p.key == PackKey::Id(id))
                {
                    p.remove(Removal::ServerRemoved);
                }
            }
            None => {
                for p in &mut self.packs {
                    p.remove(Removal::ServerRemoved);
                }
            }
        }
        self.dirty = true;
        self.run();
    }

    /// Runs the manager until nothing changes and fires due timers (vanilla's update
    /// scheduler: `ServerPackManager.tick` while updates were requested).
    fn run(&mut self) {
        loop {
            self.fire_due();
            if !self.dirty {
                break;
            }
            self.dirty = false;
            let downloading = self.update_downloads();
            if !downloading {
                self.trigger_reload();
            }
            self.cleanup();
        }
        let decide = self
            .packs
            .iter()
            .filter_map(|p| p.decide.map(|d| d.0))
            .min();
        let batch = self.batches.front().map(|b| b.0);
        self.next = [decide, batch, self.reload].into_iter().flatten().min();
    }

    fn fire_due(&mut self) {
        let now = self.clock;
        for i in 0..self.packs.len() {
            if let Some((due, accept)) = self.packs[i].decide
                && due <= now
            {
                self.packs[i].decide = None;
                self.dirty = true;
                if self.packs[i].removed() {
                    continue;
                }
                if accept {
                    self.accept(i);
                } else {
                    // The prompt's "no" (`rejectServerPacks` for the packs not accepted).
                    self.packs[i].remove(Removal::Declined);
                }
            }
        }
        while self.batches.front().is_some_and(|b| b.0 <= now) {
            if let Some((_, offers)) = self.batches.pop_front() {
                self.downloaded(&offers, &offers, &[]);
            }
        }
        if self.reload.is_some_and(|due| due <= now) {
            // `onSuccess`: every pack the reload loads is reported loaded, also those that
            // were loaded already.
            self.reload = None;
            for i in 0..self.packs.len() {
                let p = &mut self.packs[i];
                let (load, unload) = (p.reload_load, p.reload_unload);
                p.reload_load = false;
                p.reload_unload = false;
                if load {
                    p.activation = Activation::Active;
                }
                if unload {
                    p.activation = Activation::Inactive;
                }
                if load && !p.removed() {
                    let (offer, key) = (p.offer, p.key.clone());
                    self.answer(offer, key, PackStatus::Loaded);
                }
            }
            self.dirty = true;
        }
    }

    /// `ServerPackManager.updateDownloads`: starts a batch with the accepted packs not asked
    /// for yet; `true` while any accepted pack is not downloaded.
    fn update_downloads(&mut self) -> bool {
        let mut downloading = false;
        let mut batch = Vec::new();
        for p in &mut self.packs {
            if p.removed() || !p.accepted {
                continue;
            }
            if p.download != Download::Done {
                downloading = true;
            }
            if p.download == Download::Requested {
                p.download = Download::Pending;
                batch.push(p.offer);
            }
        }
        if !batch.is_empty() {
            self.start_batch(batch);
        }
        downloading
    }

    fn start_batch(&mut self, batch: Vec<u32>) {
        #[cfg(feature = "resource-pack-download")]
        if self.real_download() {
            let jobs = batch
                .iter()
                .filter_map(|o| self.packs.iter().find(|p| p.offer == *o))
                .map(|p| Job {
                    offer: p.offer,
                    url: p.url.to_string(),
                    hash: p.hash,
                })
                .collect();
            self.jobs.push(jobs);
            return;
        }
        debug_assert!(!self.real_download());
        let start = self
            .batches
            .back()
            .map_or(self.clock, |b| b.0.max(self.clock));
        let due = start + self.draw(self.setup.config.timing.download);
        self.batches.push_back((due, batch));
    }

    /// A batch ended (`ServerPackManager.onDownload`): `ok` downloaded, `failed` not.
    fn downloaded(&mut self, batch: &[u32], ok: &[u32], failed: &[u32]) {
        if !failed.is_empty() {
            let legacy = self.setup.facts.legacy;
            for p in &mut self.packs {
                if p.activation == Activation::Active {
                    continue;
                }
                if failed.contains(&p.offer) {
                    p.remove(Removal::DownloadFailed);
                } else if !legacy {
                    p.remove(Removal::Discarded);
                }
            }
        }
        for i in 0..self.packs.len() {
            let p = &mut self.packs[i];
            if !batch.contains(&p.offer) || !ok.contains(&p.offer) {
                continue;
            }
            p.download = Download::Done;
            if !p.removed() && !self.setup.facts.legacy {
                let (offer, key) = (p.offer, p.key.clone());
                self.answer(offer, key, PackStatus::Downloaded);
            }
        }
        self.dirty = true;
    }

    /// `ServerPackManager.triggerReloadIfNeeded`.
    fn trigger_reload(&mut self) {
        if self
            .packs
            .iter()
            .any(|p| p.activation == Activation::Pending)
        {
            return;
        }
        let wanted = |p: &Pack| p.accepted && p.download == Download::Done && !p.removed();
        let needed = self.packs.iter().any(|p| match p.activation {
            Activation::Inactive => wanted(p),
            Activation::Active => !wanted(p),
            Activation::Pending => false,
        });
        if !needed {
            return;
        }
        for p in &mut self.packs {
            let w = wanted(p);
            match p.activation {
                Activation::Inactive if w => {
                    p.reload_load = true;
                    p.activation = Activation::Pending;
                }
                Activation::Active if w => p.reload_load = true,
                Activation::Active => {
                    p.reload_unload = true;
                    p.activation = Activation::Pending;
                }
                _ => {}
            }
        }
        let due = self.clock + self.draw(self.setup.config.timing.load);
        self.reload = Some(due);
    }

    /// `ServerPackManager.cleanupRemovedPacks`: removed packs that are not loaded go, with
    /// their final answer.
    fn cleanup(&mut self) {
        let mut i = 0;
        while i < self.packs.len() {
            let p = &self.packs[i];
            match p.removal {
                Some(why) if p.activation == Activation::Inactive => {
                    let p = self.packs.remove(i);
                    // A real download still running for it stops (its slot is freed).
                    #[cfg(feature = "resource-pack-download")]
                    if p.download == Download::Pending && self.real_download() {
                        self.cancelled.push(p.offer);
                    }
                    if let Some(status) = why.answer() {
                        self.answer(p.offer, p.key, status);
                    }
                }
                _ => i += 1,
            }
        }
    }

    /// Real download batches to start (feature `resource-pack-download`).
    #[cfg(feature = "resource-pack-download")]
    pub(crate) fn take_jobs(&mut self) -> Vec<Vec<Job>> {
        std::mem::take(&mut self.jobs)
    }

    /// Offers whose real download is to stop (feature `resource-pack-download`).
    #[cfg(feature = "resource-pack-download")]
    pub(crate) fn take_cancelled(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.cancelled)
    }

    /// A real download batch ended.
    #[cfg(feature = "resource-pack-download")]
    pub(crate) fn batch_done(&mut self, result: BatchResult) {
        let mut ok = Vec::new();
        let mut failed = Vec::new();
        for (offer, r) in result.results {
            match r {
                Ok(f) => {
                    ok.push(offer);
                    self.event(ResourcePackEvent::Fetched {
                        offer,
                        size: f.size,
                        sha1: f.sha1,
                        saved: f.saved,
                    });
                }
                Err(download::FetchError { reason, unnoticed }) => {
                    log::info!("resource pack {offer} failed to download: {reason}");
                    if unnoticed {
                        ok.push(offer);
                    } else {
                        failed.push(offer);
                    }
                    self.event(ResourcePackEvent::FetchFailed { offer, reason });
                }
            }
        }
        self.downloaded(&result.batch, &ok, &failed);
        self.run();
    }
}

/// A finished real download batch (empty without the `resource-pack-download` feature).
pub(crate) struct PackDone(#[cfg(feature = "resource-pack-download")] BatchResult);

/// The session's real downloads (feature `resource-pack-download`; without it, or with the
/// download off, it does nothing and is never busy). One batch runs at a time; its state
/// lives here, so the driver's `select!` may drop [`PackIo::next`] without losing it. A pack
/// the manager gave up (cancelled, removed or replaced) stops downloading at once and frees
/// the slot for the next batch.
#[derive(Default)]
pub(crate) struct PackIo {
    #[cfg(feature = "resource-pack-download")]
    ctx: Option<Arc<DownloadCtx>>,
    #[cfg(feature = "resource-pack-download")]
    queue: VecDeque<Vec<Job>>,
    #[cfg(feature = "resource-pack-download")]
    running: Option<Batch>,
}

impl fmt::Debug for PackIo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PackIo")
            .field("busy", &self.busy())
            .finish_non_exhaustive()
    }
}

impl PackIo {
    /// The driver of a session of `client`.
    #[allow(unused_variables, reason = "used with the download feature")]
    pub(crate) fn new(
        config: &PackConfig,
        version: GameVersion,
        connector: &ghast_auth::connect::Connector,
        name: &str,
        uuid: Uuid,
    ) -> Self {
        #[cfg(feature = "resource-pack-download")]
        if let Some(d) = &config.download {
            return Self {
                ctx: Some(Arc::new(DownloadCtx::new(
                    d.clone(),
                    connector.clone(),
                    version,
                    download::headers(version, name, uuid),
                ))),
                ..Self::default()
            };
        }
        Self::default()
    }

    /// A batch is running (the driver then waits on [`PackIo::next`] too).
    #[inline]
    pub(crate) fn busy(&self) -> bool {
        #[cfg(feature = "resource-pack-download")]
        {
            self.running.is_some()
        }
        #[cfg(not(feature = "resource-pack-download"))]
        {
            false
        }
    }

    /// Takes the batches `packs` asked for and starts the next one if none runs.
    #[inline]
    #[allow(unused_variables, reason = "used with the download feature")]
    pub(crate) fn pump(&mut self, packs: Option<&mut ServerPacks>) {
        #[cfg(feature = "resource-pack-download")]
        {
            if let Some(p) = packs {
                self.queue.extend(p.take_jobs());
                self.cancel(&p.take_cancelled());
            }
            if self.running.is_none()
                && self.ctx.is_some()
                && let Some(jobs) = self.queue.pop_front()
            {
                self.running = Some(Batch::new(jobs));
            }
        }
    }

    /// Stops the downloads of `offers` (queued or running).
    #[cfg(feature = "resource-pack-download")]
    fn cancel(&mut self, offers: &[u32]) {
        if offers.is_empty() {
            return;
        }
        self.queue.retain_mut(|b| {
            b.retain(|j| !offers.contains(&j.offer));
            !b.is_empty()
        });
        if let Some(b) = &mut self.running {
            b.cancel(offers);
            if b.is_spent() {
                self.running = None;
            }
        }
    }

    /// The running batch's end (pending forever when none runs).
    pub(crate) async fn next(&mut self) -> PackDone {
        #[cfg(feature = "resource-pack-download")]
        if let (Some(ctx), Some(b)) = (&self.ctx, &mut self.running) {
            let r = b.run(ctx).await;
            self.running = None;
            return PackDone(r);
        }
        std::future::pending().await
    }

    /// Hands a finished batch to `packs` and starts the next.
    #[allow(unused_variables, reason = "used with the download feature")]
    pub(crate) fn finish(&mut self, done: PackDone, packs: &mut ServerPacks) {
        #[cfg(feature = "resource-pack-download")]
        {
            // A pack given up after its download ended is not reported.
            let mut r = done.0;
            let cancelled = packs.take_cancelled();
            r.batch.retain(|o| !cancelled.contains(o));
            r.results.retain(|x| !cancelled.contains(&x.0));
            self.cancel(&cancelled);
            packs.batch_done(r);
            self.pump(Some(packs));
        }
    }
}

/// The configuration state's pack clock: client ticks from the wall clock, counted only while
/// a timer waits (the manager's clock stands still otherwise, like in play).
#[derive(Debug)]
pub(crate) struct PackClock {
    last: tokio::time::Instant,
}

impl PackClock {
    pub(crate) fn new() -> Self {
        Self {
            last: tokio::time::Instant::now(),
        }
    }

    /// Moves the manager's clock by the whole ticks passed since the last sync.
    pub(crate) fn sync(&mut self, packs: Option<&mut ServerPacks>) {
        let now = tokio::time::Instant::now();
        match packs {
            Some(p) if p.next_due().is_some() => {
                let ticks =
                    now.saturating_duration_since(self.last).as_millis() / crate::TICK.as_millis();
                if ticks > 0 {
                    let ticks = u32::try_from(ticks).unwrap_or(u32::MAX);
                    p.advance(u64::from(ticks));
                    self.last += crate::TICK * ticks;
                }
            }
            _ => self.last = now,
        }
    }

    /// When the manager's next timer is due.
    pub(crate) fn wake(&self, packs: Option<&ServerPacks>) -> Option<tokio::time::Instant> {
        let p = packs?;
        let ticks = p.next_due()?.saturating_sub(p.clock());
        Some(self.last + crate::TICK * u32::try_from(ticks).unwrap_or(u32::MAX))
    }
}

/// Sleeps until `at` (forever when `None`).
pub(crate) async fn sleep_until(at: Option<tokio::time::Instant>) {
    match at {
        Some(t) => tokio::time::sleep_until(t).await,
        None => std::future::pending().await,
    }
}

/// The manager's answers as configuration-state packets (26.x: packs with ids only).
pub(crate) fn config_answers(p: &mut ServerPacks) -> Vec<crate::common::ConfigOutbound> {
    p.answers
        .drain(..)
        .filter_map(|(_, key, status)| match key {
            PackKey::Id(id) => Some(crate::common::ConfigOutbound::ResourcePackStatus {
                id,
                result: status.wire(),
            }),
            PackKey::Legacy(_) => None,
        })
        .collect()
}

/// The hash a 1.8 status echoes (at most 40 UTF-16 units, like the packet's constructor).
fn truncate_hash(hash: &str) -> Box<str> {
    let mut units = 0;
    let mut end = 0;
    for (i, c) in hash.char_indices() {
        units += c.len_utf16();
        if units > 40 {
            break;
        }
        end = i + c.len_utf8();
    }
    hash[..end].into()
}

/// The announced SHA-1 when it is 40 hex digits (`any_case`: `[a-fA-F0-9]`, else 1.8.9's
/// `[a-f0-9]`).
fn sha1_hex(hash: &str, any_case: bool) -> Option<[u8; 20]> {
    let b = hash.as_bytes();
    if b.len() != 40 {
        return None;
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' if any_case => Some(c - b'A' + 10),
        _ => None,
    };
    let mut out = [0; 20];
    for (i, o) in out.iter_mut().enumerate() {
        *o = nibble(b[2 * i])? << 4 | nibble(b[2 * i + 1])?;
    }
    Some(out)
}

/// The 26.x client's URL check (`parseResourcePackUrl`: `new URL(url)` parses and its
/// protocol is `http` or `https`). `java.net.URL` is lenient; approximated here: a scheme
/// (letters, digits, `+ - .`, starting with a letter; case-insensitive) that is `http` or
/// `https`, an IPv6 literal closed, a port of digits only.
#[cfg_attr(not(ghast_modern), allow(dead_code))]
pub(crate) fn modern_url_valid(url: &str) -> bool {
    let url = url.trim_matches(|c: char| c <= ' ');
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return false;
    }
    let Some(auth) = rest.strip_prefix("//") else {
        return true;
    };
    let auth = &auth[..auth.find(['/', '?', '#']).unwrap_or(auth.len())];
    let host_port = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
    let port = if let Some(v6) = host_port.strip_prefix('[') {
        let Some(close) = v6.find(']') else {
            return false;
        };
        match &v6[close + 1..] {
            "" => None,
            p => match p.strip_prefix(':') {
                Some(p) => Some(p),
                None => return false,
            },
        }
    } else {
        host_port.rsplit_once(':').map(|(_, p)| p)
    };
    port.is_none_or(|p| {
        p.is_empty() || (p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<i32>().is_ok())
    })
}

#[cfg(test)]
mod tests;
