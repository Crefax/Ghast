//! ghast: a headless Minecraft Java Edition client / bot library.
//!
//! This facade re-exports the bot API of [`ghast-client`](ghast_client) at the top level and
//! the lower layers as modules:
//!
//! | module | crate | what |
//! |---|---|---|
//! | (root) | `ghast-client` | [`Client`], [`Behavior`], [`TickContext`], the tick loop |
//! | [`protocol`] | `ghast-protocol` | packets per version, framing, compression, encryption, NBT |
//! | [`auth`] | `ghast-auth` | offline identities, SOCKS5, login crypto, Microsoft accounts |
//! | [`data`] | `ghast-data` | blocks, collision shapes, items, entities |
//! | `ext` (feature `ext`) | `ghast-ext` | sequential async helpers: look, dig, place, equip, containers, chat, events |
//! | `plugins` (feature `plugins`) | `ghast-plugins` | ready-made plugins (experimental): auto-eat; the plugin API itself is in `ext` |
//! | `pathfinder` (feature `pathfinder`) | `ghast-pathfinder` | physics-validated A* path planning and following |
//! | `viewer` (feature `viewer`) | `ghast-viewer` | bot screen: live 3D view in the browser, recordings, replays |
//!
//! Supported versions: 1.8.9, 1.12.2, 1.16.5, 26.1, 26.2, 26.3, 26.4 and 26.4.1. See the `afk` and `chat` examples:
//!
//! ```text
//! cargo run -p ghast --example afk -- --host localhost --port 25565 --username Bot --version 1.8.9
//! ```
//!
//! ## Features
//!
//! Every supported Minecraft version is a cargo feature (`v1_8`, `v1_12_2`, `v1_16_5`, `v26_1`,
//! `v26_2`, `v26_3`, `v26_4`), all on by default; drop the ones you never connect with to cut compile
//! time and binary size. The version is picked at run time with [`GameVersion`]
//! (`#[non_exhaustive]`: new versions arrive in patch releases). Optional features, off by
//! default:
//!
//! - `microsoft`: online-mode servers (Microsoft account login, session-server join; pulls in an
//!   HTTPS client).
//! - `ext`: `ghast::ext`, sequential async helpers.
//! - `plugins` (experimental: may change in any release before 1.0; implies `ext`): plugins and
//!   control leases in `ghast::ext` (`Ext::plugin`, `Bot::acquire`), the ready-made plugins in
//!   `ghast::plugins` (auto-eat) and, with `viewer`, the viewer as a plugin. The guide's
//!   "Plugins" chapter (`docs/book/src/plugins.md` in the repository) and the
//!   `plugin_template` example show how to write one.
//! - `pathfinder`: `ghast::pathfinder`; with `ext` also `Bot::goto` / `Bot::follow_path`.
//! - `viewer`: `ghast::viewer`, the bot screen in the browser.
//!
//! ## Many bots
//!
//! One bot: a `current_thread` tokio runtime. Many bots in one process: [`Swarm`] (worker
//! threads with one current-thread runtime each; bots are placed on the least-loaded one).

#![forbid(unsafe_code)]
#![warn(missing_docs, unnameable_types)]

pub use ghast_client::*;

/// The network protocol (`ghast-protocol`).
pub use ghast_protocol as protocol;

/// Connection setup and authentication (`ghast-auth`).
pub use ghast_auth as auth;

/// Static game data (`ghast-data`).
pub use ghast_data as data;

/// Sequential async helpers on the tick model (`ghast-ext`, feature `ext`). With the
/// `pathfinder` feature too, `Bot::goto` walks planned paths.
#[cfg(feature = "ext")]
pub use ghast_ext as ext;

/// Ready-made plugins for [`ext::Ext::plugin`] (`ghast-plugins`, feature `plugins`;
/// experimental: may change in any release before 1.0).
#[cfg(feature = "plugins")]
pub use ghast_plugins as plugins;

/// Physics-validated path planning and following (`ghast-pathfinder`, feature `pathfinder`).
#[cfg(feature = "pathfinder")]
pub use ghast_pathfinder as pathfinder;

/// The bot screen: a live 3D view of the bot's world in the browser, with recordings and
/// replays (`ghast-viewer`, feature `viewer`). Textures come from Mojang's client jar, fetched
/// at run time.
#[cfg(feature = "viewer")]
pub use ghast_viewer as viewer;

/// The repository README's Rust code blocks, checked by `cargo test --doc` (they use 1.8 and
/// 26.2). The file lies outside this crate's package, so this exists only in doctest builds.
#[cfg(all(doctest, feature = "v1_8", feature = "v26_2"))]
#[doc = include_str!("../../../README.md")]
pub struct RepoReadmeDoctests;

/// The mdBook guide's Rust code blocks (`docs/book/src`), checked by `cargo test --doc` (they
/// use 1.8). Like the repository README, only in doctest builds.
#[cfg(all(doctest, feature = "v1_8"))]
pub mod book_doctests {
    /// `getting-started.md`.
    #[doc = include_str!("../../../docs/book/src/getting-started.md")]
    pub struct GettingStarted;
    /// `interests.md`.
    #[doc = include_str!("../../../docs/book/src/interests.md")]
    pub struct InterestsChapter;
    /// `introduction.md`.
    #[doc = include_str!("../../../docs/book/src/introduction.md")]
    pub struct Introduction;
    /// `tick-model.md`.
    #[doc = include_str!("../../../docs/book/src/tick-model.md")]
    pub struct TickModel;
    /// `versions-and-features.md`.
    #[doc = include_str!("../../../docs/book/src/versions-and-features.md")]
    pub struct VersionsAndFeatures;
    /// `oracle.md`.
    #[doc = include_str!("../../../docs/book/src/oracle.md")]
    pub struct Oracle;
    /// `grim-vs-vanilla.md`.
    #[doc = include_str!("../../../docs/book/src/grim-vs-vanilla.md")]
    pub struct GrimVsVanilla;
    /// `plugins.md` (also needs the `plugins` and `pathfinder` features).
    #[cfg(all(feature = "plugins", feature = "pathfinder"))]
    #[doc = include_str!("../../../docs/book/src/plugins.md")]
    pub struct PluginsChapter;
}
