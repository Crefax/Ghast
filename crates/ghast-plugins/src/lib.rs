//! Ready-made plugins for ghast bots, installed next to the main task with
//! [`ghast_ext::Ext::plugin`].
//!
//! **Experimental: may change in any release before 1.0** (like the plugin API of ghast-ext
//! it builds on, feature `plugins` there).
//!
//! - [`AutoEat`]: eats when the bot gets hungry. It takes the controls for the few seconds it
//!   eats (a walk of the main task pauses and goes on afterwards), picks the food by hunger
//!   points, skips poisonous food and keeps golden apples for low health.
//!
//! The bot screen of `ghast-viewer` is a plugin too (its feature `plugin`): install a
//! `Viewer` with `Ext::plugin` instead of wrapping the behaviour with `Viewer::watch`.
//!
//! ```no_run
//! use ghast_client::{Account, Client, GameVersion};
//! use ghast_ext::Ext;
//! use ghast_plugins::AutoEat;
//! use ghast_plugins::auto_eat::AutoEatEvent;
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let mut bot = Ext::new(|bot| async move {
//!     let mut eaten = bot.subscribe::<AutoEatEvent>();
//!     while let Some(ev) = eaten.recv().await {
//!         if let AutoEatEvent::Ate { item, food } = ev {
//!             println!("ate {item}, food {food}");
//!         }
//!     }
//!     Ok(())
//! })
//! .plugin(AutoEat::new());
//!
//! let client = Client::new("localhost:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?);
//! client.run(&mut bot).await?;
//! # Ok(()) }
//! ```
//!
//! Versions: one cargo feature each, `v1_8`, `v1_12_2`, `v1_16_5`, `v26_1`, `v26_2`, `v26_3`,
//! `v26_4` (default: all), forwarded to ghast-client and ghast-ext.

#![forbid(unsafe_code)]
#![warn(missing_docs, rust_2018_idioms, unreachable_pub, unnameable_types)]
// Without a version feature the crate builds (every item lookup answers "unknown").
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
    allow(unused_variables, dead_code, unreachable_code)
)]

pub mod auto_eat;

pub use auto_eat::AutoEat;

/// The README's Rust code blocks, checked by `cargo test --doc`.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
