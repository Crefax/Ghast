//! Headless Minecraft Java Edition client for the ghast library.
//!
//! - [`Client`]: connect (directly or through a SOCKS5 proxy, see [`ghast_auth::connect`]),
//!   handshake, login (offline; online mode with the `microsoft` feature), compression and
//!   encryption, then the play state: keep-alives, teleports, window confirms, health,
//!   respawn, chat.
//! - A fixed 50 ms tick loop with vanilla's tick order (see [`engine`](crate::TickContext)
//!   for the details): inbound packets → [`Behavior::tick`] (actions written immediately) →
//!   rotation → movement → exactly one movement packet (26.1 also: `player_loaded` once the
//!   level is in, `player_input`, and `tick_end` closing every tick).
//! - A version-agnostic API: behaviours see [`TickContext`] and the types of [`common`],
//!   never packets. The connection is generic over the protocol version
//!   ([`version::ClientVersion`]), so each supported version is monomorphised.
//! - Packets nobody needs are dropped before they are decoded; a behaviour opts into more
//!   with [`Behavior::interests`].
//!
//! Supported versions: 1.8.9 (protocol 47), 1.12.2 (340), 1.16.5 (754), 26.1 – 26.1.2 (775),
//! 26.2 (776), 26.3 (777) and 26.4 (778), one cargo feature each (`v1_8`, `v1_12_2`, `v1_16_5`,
//! `v26_1`, `v26_2`, `v26_3`, `v26_4`; default: all), and 1.12.1 (338), 1.16.2 (751), 1.16.3 (753), 26.4.1 (779) with their row's feature. What a version can do is its [`version::Capabilities`] row ([`GameVersion::caps`]).
//! Server dialogs (26.1+) are in [`dialog`]. Many bots in one process: [`Swarm`]. The server
//! list ping (status, player count, latency, version detection) without logging in: [`status`].
//!
//! ```no_run
//! use ghast_client::{Account, Behavior, Client, GameVersion, Interests, TickContext};
//!
//! struct Echo;
//! impl Behavior for Echo {
//!     fn interests(&self) -> Interests {
//!         Interests::CHAT
//!     }
//!     fn tick(&mut self, ctx: &mut TickContext<'_>) {
//!         let lines: Vec<String> = ctx.events().chat.iter().map(|m| m.plain()).collect();
//!         for line in lines {
//!             println!("chat: {line}");
//!         }
//!         if ctx.is_dead() {
//!             ctx.respawn();
//!         }
//!     }
//! }
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let client = Client::new("localhost:25565".parse()?, GameVersion::V1_8_9, Account::offline("Steve")?);
//! let end = client.run(&mut Echo).await?;
//! println!("session ended: {end:?}");
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(test, recursion_limit = "256")]
#![warn(missing_docs, rust_2018_idioms, unreachable_pub, unnameable_types)]
// Without a version feature the client compiles (every connect fails with
// `ClientError::VersionNotEnabled`) but the per-version machinery is unused.
#![cfg_attr(
    not(any(
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )),
    allow(dead_code, unused_variables, unused_imports)
)]

pub mod book;
mod client;
pub mod common;
pub mod cooldown;
pub mod dialog;
mod engine;
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine/tests/bench.rs"]
mod engine_bench;
pub mod entity_items;
mod error;
pub mod fishing;
pub mod hands;
pub mod hud;
mod interact;
mod interest;
pub mod maps;
pub mod movement;
pub mod packs;
/// ghast-physics' oracle golden readers (26.1 player state from a golden record), shared by the
/// engine replays of physics goldens.
#[cfg(all(test, feature = "v26_1", feature = "v1_8", feature = "v1_16_5"))]
#[path = "../../ghast-physics/tests/common/mod.rs"]
#[allow(
    clippy::all,
    dead_code,
    unused_imports,
    unexpected_cfgs,
    unreachable_pub,
    missing_docs
)]
mod phys_golden;
pub mod plugin_channel;
#[cfg(any(
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
mod record;
pub mod rotation;
pub mod scoreboard;
pub mod sign;
mod sim;
mod srv;
pub mod status;
pub mod swarm;
/// Language tables for [`ChatMessage::plain_with`] (from `ghast-protocol`; the game's language
/// files are not shipped, load your own).
pub mod lang {
    pub use ghast_protocol::chat::{Translate, Translation, parse_lang, parse_language_json};
}
pub mod teams;
#[cfg_attr(
    not(any(
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )),
    allow(dead_code)
)]
pub mod throw;
#[cfg(all(test, feature = "v1_8"))]
mod trace_replay;
pub mod version;

/// The `bytes` crate of [`RawInbound::body`] and the packet bodies, re-exported.
pub use bytes;
pub use client::{Account, Client, TICK};
pub use common::{
    ChatMessage, ClientSettings, Controls, Face, GameMode, Health, MountJump, Pose, TickRate, Vec3,
    Vehicle, WorldTime,
};
pub use engine::{
    Behavior, ClickRefused, ClickTicket, Idle, RawInbound, TeleportEvent, TeleportKind,
    TickContext, TickEvents, TickView,
};
pub use error::{ClientError, SessionEnd};
pub use ghast_auth::chat::ProfileKeys;
pub use ghast_entity as entity;
pub use ghast_inventory as inventory;
pub use ghast_protocol::BlockPos;
pub use ghast_world as world;
pub use hands::{BlockHit, Button, Buttons, PressOutcome};
pub use interest::Interests;
pub use sim::{BiomeEntry, DimensionInfo, ForceStepPosition, WorldView};
pub use swarm::{BotContext, BotError, BotHandle, ShutdownReport, Swarm, SwarmBuilder};
pub use version::GameVersion;

/// Re-exports of the connection setup types from `ghast-auth`.
pub mod connect {
    pub use ghast_auth::connect::{
        ConnectError, Connector, DEFAULT_SRV_TIMEOUT, ProxyPolicy, ResolveSrv, Route,
        ServerConnection, SrvRecord, TargetAddr, Timeouts,
    };
    pub use ghast_auth::socks5::Socks5Proxy;
    pub use ghast_auth::srv::DnsSrvResolver;
    #[cfg(feature = "dns-over-https")]
    pub use ghast_auth::srv::DohSrvResolver;
}

/// The README's Rust code blocks, checked by `cargo test --doc`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
