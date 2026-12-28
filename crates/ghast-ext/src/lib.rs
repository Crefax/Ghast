//! Sequential, mineflayer-style helpers for ghast bots.
//!
//! ghast's bot API is a per-tick state machine ([`ghast_client::Behavior::tick`]): exact and
//! cheap, but every multi-step job ("turn, then dig, then wait for the block") becomes an
//! explicit state enum. ghast-ext lets you write the same job as straight-line async code,
//! without giving up the tick model:
//!
//! ```no_run
//! use ghast_client::{Account, BlockPos, Client, Face, GameVersion, Interests};
//! use ghast_ext::{Event, Ext};
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let mut bot = Ext::new(|bot| async move {
//!     let below = BlockPos::new(0, 63, 2);
//!     bot.look_at_block(below, None).await?;
//!     bot.dig(below).await?;                       // tool choice + vanilla dig time
//!     bot.equip("cobblestone").await?;
//!     bot.place(BlockPos::new(0, 62, 2), Face::Up).await?;
//!     let ores = bot.find_blocks(|b: ghast_ext::Block| b.is_ore(), 32.0, 10).await?;
//!     bot.wait_for(|ev| matches!(ev, Event::Chat(m) if m.plain().contains("hi"))).await?;
//!     bot.chat("hello");
//!     Ok(())
//! })
//! .interests(Interests::CHAT | Interests::ENTITIES);
//!
//! let client = Client::new("localhost:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?);
//! client.run(&mut bot).await?;
//! # Ok(()) }
//! ```
//!
//! # How it works
//!
//! [`Ext`] is a [`ghast_client::Behavior`] with a tiny single-threaded executor inside.
//! Every tick it polls the tasks that are ready. A task reaches the game only through
//! [`Bot::with`]: it hands over a closure, the executor runs it with the tick's
//! [`ghast_client::TickContext`] and resumes the task in the same tick. So:
//!
//! - every action is written inside [`ghast_client::Behavior::tick`], before the tick's
//!   single movement packet, in call order, exactly as hand-written behaviours do;
//! - the core's guarantees hold unchanged: dig / place are refused unless the **sent**
//!   crosshair is on the block (the helpers aim first and act on a later tick), clicks are
//!   refused while turning and while another click is in flight (the helpers wait and
//!   retry), rotation is whole mouse counts;
//! - nothing runs between ticks, and while the server is silent the behaviour (and with it
//!   every task) is on hold;
//! - the aim turns at most 14° yaw / 10.5° pitch per tick
//!   ([`ghast_client::Client::turn_rate`]): call [`Bot::look`] / [`Bot::look_at`] before
//!   driving or acting in a new direction (they return once the server has the look; the
//!   action helpers aim by themselves);
//! - never block inside a task (a blocking read, `std::thread::sleep`, a long computation):
//!   the tasks run inside the tick, so a blocked task freezes the whole session (no packets,
//!   no keep-alive answers, no ticks). Run such work on another thread
//!   (`std::thread::spawn`, `tokio::task::spawn_blocking`) and await its answer (a oneshot
//!   channel): a waker from another executor resumes the task at the next tick;
//! - no `unsafe`: the context never leaves the tick.
//!
//! Helpers fail with [`Error`] when the world changes under them: a teleport / setback or a
//! death interrupts what is running ([`Ext::interrupt_on_teleport`]), and the end of the
//! session drops (cancels) every task. Dropping a helper's future releases the buttons and
//! keys it held, closes the inventory screen it opened and puts a stack it carried on the
//! cursor back.
//!
//! # Owners and control leases
//!
//! The main task and each plugin (feature `plugins`) are *owners*; a [`Bot`] handle carries
//! its owner, so clones and [`Bot::spawn`]ed tasks act for the same one. The player's
//! controls come in four parts: the movement keys, the look, the hands (buttons, held slot,
//! swings, item use, digging and placing) and inventory windows. Each helper takes the parts
//! it uses for as long as it runs, through a lease (`Bot::acquire`, feature `plugins`):
//!
//! | helpers | controls |
//! |---|---|
//! | `look`, `look_at`, `look_at_block` | look |
//! | `dig` / `dig_with`, `place`, `activate_block`, `attack`, `interact`, `fill_bucket` | look, hands (`dig_with` from the inventory: also windows) |
//! | `consume`, `right_click`, `drop_held`, `cast`, `reel_in`, `boost`, `equip`, `equip_for_block` | hands (equipping from the main inventory: also windows) |
//! | `click`, `close_window`, `stow_cursor`, `swap_to_hotbar`, `drop_slot`, `move_items`, `put_item`, `toss`, `deposit`, `withdraw`, sign and bed screens | windows (`edit_book`: also hands) |
//! | `open_container` | look, hands, windows; windows stay taken until the container is closed |
//! | `walk_straight_to`, `follow_straight` | keys, look |
//! | `goto*`, `follow_path*` | keys, look; hands unless the planner may neither click doors nor dig nor place |
//! | `mount` | keys, look, hands |
//! | `dismount` | keys, hands; `ride_jump` / `dash`: keys |
//!
//! Inside one owner nothing is arbitrated: two tasks of the same owner aiming in the same
//! tick override each other (the last `set_aim` wins), and a turning look blocks clicks, so
//! one task should drive the look and the keys at a time. Between owners, a helper waits
//! while another owner holds what it needs; when an owner of a higher priority asks for its
//! controls it hands them over at its next safe moment (between two steps of a turn, a dig
//! or a walk; never with a stack on the cursor, inside a click sequence or while eating;
//! a walk brakes for it but swims, climbs or falls on until it stands), and then goes on
//! by itself once they are back: a dig or a short helper starts over, a walk plans again
//! from where the bot stands. Only an urgent owner (`Priority::URGENT`) takes the controls
//! by force when they are not handed over within `Ext::yield_limit` ticks (as does the
//! deadlock rule, when two owners each hold what the other waits for). Without plugins
//! every lease is granted at once and changes nothing, tick for tick. The fire-and-forget
//! calls ([`Bot::set_controls`], [`Bot::activate_item`], [`Bot::select_slot`]) made while
//! another owner holds their control are applied once it is free again (the latest call
//! wins), and an owner's latest such keys come back after another owner held the control
//! (not those it set while it held the control through its own lease); [`Bot::swing`] and
//! [`Bot::left_click`] are dropped then.

#![forbid(unsafe_code)]
#![warn(missing_docs, rust_2018_idioms, unreachable_pub, unnameable_types)]
// Without a version feature the crate builds (every lookup answers "unknown") but the
// per-version arms are gone.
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

mod actions;
mod control;
mod error;
mod events;
mod executor;
mod find;
mod fishing;
#[cfg(feature = "pathfinder")]
mod goto;
mod items;
mod look;
mod maps;
mod nav;
#[cfg(feature = "plugins")]
mod notify;
#[cfg(feature = "plugins")]
mod plugin;
mod ride;
mod screens;
mod walk;

/// Without the feature `plugins` no plugin can be installed: the executor's hooks are no-ops.
#[cfg(not(feature = "plugins"))]
mod plugin {
    use std::borrow::Cow;
    use std::sync::Weak;

    use ghast_client::dialog::{Dialog, DialogAnswer};
    use ghast_client::{GameVersion, Interests, TickView};

    use crate::Error;
    use crate::control::OwnerId;
    use crate::executor::Bot;

    /// A typed subscription's queue (never created without the feature).
    pub(crate) trait TypedSub: Send + Sync {}

    pub(crate) fn take_typed(
        typed: &mut Vec<(std::any::TypeId, Weak<dyn TypedSub>)>,
    ) -> Vec<std::sync::Arc<dyn TypedSub>> {
        typed.clear();
        Vec::new()
    }

    pub(crate) fn wake_all(_: Vec<std::sync::Arc<dyn TypedSub>>) {}

    /// No plugins.
    #[derive(Default)]
    pub(crate) struct Plugins;

    impl Plugins {
        pub(crate) fn is_empty(&self) -> bool {
            true
        }
        pub(crate) fn check(&self) -> Result<(), Error> {
            Ok(())
        }
        pub(crate) fn start(&mut self, _: &Bot) {}
        pub(crate) fn finished(&mut self) -> Vec<(OwnerId, String, Error)> {
            Vec::new()
        }
        pub(crate) fn interests(&self) -> Interests {
            Interests::NONE
        }
        pub(crate) fn raw_packets(
            &self,
            _: GameVersion,
            base: Cow<'static, [i32]>,
        ) -> Cow<'static, [i32]> {
            base
        }
        pub(crate) fn after_tick(&mut self, _: &TickView<'_>) {}
        pub(crate) fn configuration_dialog(&self, _: &Dialog) -> Option<DialogAnswer> {
            None
        }
        pub(crate) fn stop(&mut self, _: &str) {}
    }
}

pub use actions::DigOptions;
#[cfg(feature = "plugins")]
pub use control::{Acquire, Checkpoint, Control, Lease, Priority, Resume};
pub use error::Error;
pub use events::{Event, Events, NextEvent};
pub use executor::{Bot, Ext, JoinHandle, Timeout, WaitTicks, WhenDone, With};
pub use find::{Block, BlockMatch, EntityInfo};
/// The path finder ([`Bot::goto`]), re-exported (feature `pathfinder`).
#[cfg(feature = "pathfinder")]
pub use ghast_pathfinder as pathfinder;
pub use items::{Container, ItemMatch, item_id, item_name};
pub use look::{turn_toward, yaw_pitch};
pub use maps::FramedMap;
#[cfg(feature = "plugins")]
pub use notify::{Changes, Notified, Notify};
#[cfg(feature = "plugins")]
pub use plugin::{CheckError, Installed, NextValue, Plugin, Subscription};
pub use ride::Ride;
pub use walk::{Walk, WalkReader};

/// The game versions whose data this crate's own version features include (the name
/// lookups [`Block::from_name`], [`item_id`], ... answer "unknown" for the others). Usually
/// the same as [`ghast_client::GameVersion::enabled`]; it can be fewer when another crate of
/// the build turns on more ghast-client versions.
///
/// ```
/// for &v in ghast_ext::VERSIONS {
///     assert!(v.enabled());
///     assert!(ghast_ext::item_id(v, "bread").is_some());
/// }
/// ```
pub const VERSIONS: &[ghast_client::GameVersion] = &[
    #[cfg(feature = "v1_8")]
    ghast_client::GameVersion::V1_8_9,
    #[cfg(feature = "v1_12_2")]
    ghast_client::GameVersion::V1_12_1,
    #[cfg(feature = "v1_12_2")]
    ghast_client::GameVersion::V1_12_2,
    #[cfg(feature = "v1_16_5")]
    ghast_client::GameVersion::V1_16_2,
    #[cfg(feature = "v1_16_5")]
    ghast_client::GameVersion::V1_16_3,
    #[cfg(feature = "v1_16_5")]
    ghast_client::GameVersion::V1_16_5,
    #[cfg(feature = "v26_1")]
    ghast_client::GameVersion::V26_1,
    #[cfg(feature = "v26_2")]
    ghast_client::GameVersion::V26_2,
    #[cfg(feature = "v26_3")]
    ghast_client::GameVersion::V26_3,
    #[cfg(feature = "v26_4")]
    ghast_client::GameVersion::V26_4,
    #[cfg(feature = "v26_4")]
    ghast_client::GameVersion::V26_4_1,
];

/// The README's Rust code blocks, checked by `cargo test --doc` (they use the path finder).
#[cfg(all(doctest, feature = "pathfinder"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
