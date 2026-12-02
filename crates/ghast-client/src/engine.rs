//! The deterministic client core: game state, the behaviour contract and the tick.
//!
//! No I/O and no clock here: the connection feeds decoded [`Inbound`] packets and the time
//! in, and takes the [`Outbound`] packets out, so the tick order can be tested without a
//! socket.
//!
//! # Tick model
//!
//! Mirrors 1.8.9 `MinecraftClient.tick` as recorded in vanilla-client packet traces (and is the same
//! in 1.16.5):
//!
//! 1. inbound packets that arrived since the last tick have been applied (on arrival, like
//!    vanilla's per-frame task queue; keep-alives, teleports and window confirms are
//!    answered then);
//! 2. [`Behavior::tick`] runs. Actions (`chat`, `select_slot`, `swing`, `respawn`, …) are
//!    written immediately, in call order, before this tick's movement packet;
//!    [`TickContext::set_aim`] / [`TickContext::set_controls`] only record intent;
//! 3. held slot sync → rotation step (whole mouse counts) → movement step → sprint change →
//!    sneak change → exactly one movement packet.
//!
//! The server therefore judges this tick's actions with the *previous* tick's sent pose
//! ([`TickContext::sent`]).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::common::{
    Abilities, ChatMessage, ClientSettings, Controls, GameMode, Health, Inbound, MovePacket,
    Outbound, Pose, Vec3,
};
use crate::hands::{self, BlockHit, Buttons, DigFactors, Hands, HandsIo};
use crate::interest::Interests;
use crate::rotation::Rotation;
use crate::sim::{Crosshair, PickQuery, Sim, WorldView};
use crate::version::{Capabilities, GameVersion};

/// Pending chat messages kept for the behaviour; more are dropped (and counted) while the
/// behaviour is not ticking.
const MAX_PENDING_CHAT: usize = 512;

/// A bot behaviour: the code that decides what the player does each tick.
///
/// Behaviours never see packets or versions: they read a [`TickContext`] and call its
/// actions. A panic in a behaviour stops that behaviour (its [`Behavior::stop`] is called with
/// `"panic"`) but not the connection: the player keeps standing and answering the server.
pub trait Behavior {
    /// Name for logs.
    fn name(&self) -> &str {
        "behavior"
    }

    /// Optional packet groups this behaviour needs. Read every tick; a change updates the
    /// packet filter. Everything not asked for is dropped before it is decoded.
    fn interests(&self) -> Interests {
        Interests::NONE
    }

    /// Extra clientbound play packet ids (of `version`) to copy undecoded into
    /// [`TickEvents::raw`], including packets the core consumes itself (the core's handling
    /// does not change). Read every tick like [`Behavior::interests`]; a change updates the
    /// packet filter. Decoding is the behaviour's job (`ghast::protocol::v1_8::play::clientbound`
    /// / `v1_16_5`). A behaviour made of modules returns the union of their lists
    /// (`Cow::Owned([a.ids(version), b.ids(version)].concat())`; duplicates are harmless).
    /// Most needs have typed events now: [`TickEvents::effects`], [`TickEvents::hurt`],
    /// [`TickEvents::deaths`], [`TickEvents::item_use`], [`TickEvents::entities`],
    /// [`TickContext::spawn_position`].
    fn raw_packets(&self, version: GameVersion) -> std::borrow::Cow<'static, [i32]> {
        let _ = version;
        std::borrow::Cow::Borrowed(&[])
    }

    /// Called on the first tick the player is in the world, before that tick's
    /// [`Behavior::tick`] (both see the same events).
    fn start(&mut self, ctx: &mut TickContext<'_>) {
        let _ = ctx;
    }

    /// Called every tick while the player is in the world and the server is answering.
    fn tick(&mut self, ctx: &mut TickContext<'_>);

    /// Whether the behaviour still wants ticks. Once it returns `false` the behaviour is done:
    /// it is not ticked again (the player keeps standing and answering the server) and
    /// [`Behavior::stop`] still runs when the session ends. Read after every start / tick.
    fn running(&self) -> bool {
        true
    }

    /// Called after every tick's movement step (also while the behaviour is on hold or has
    /// finished), with a read-only view of what the server now has: the pose sent this tick,
    /// the world, entities and inventory. For observers (a viewer, a recorder); it cannot act.
    /// Default: nothing.
    ///
    /// ```
    /// use ghast_client::{Behavior, TickContext, TickView};
    ///
    /// /// Logs where the server has the player, once a second.
    /// struct Tracker;
    ///
    /// impl Behavior for Tracker {
    ///     fn tick(&mut self, _ctx: &mut TickContext<'_>) {}
    ///
    ///     fn after_tick(&mut self, view: &TickView<'_>) {
    ///         if view.tick() % 20 == 0 {
    ///             let p = view.sent();
    ///             println!("{} {:?} in {}", view.tick(), p.pos, view.dimension());
    ///         }
    ///     }
    /// }
    /// ```
    fn after_tick(&mut self, view: &TickView<'_>) {
        let _ = view;
    }

    /// Called once when the session ends (or the behaviour panicked).
    fn stop(&mut self, reason: &str) {
        let _ = reason;
    }

    /// 26.1+: a dialog the server shows during the configuration state, before the player is in
    /// the world (behaviours do not tick there). Called only with [`Interests::DIALOGS`]; the
    /// client sends the returned answer at once, as vanilla would for that button (see
    /// [`crate::dialog`]); `None` leaves the dialog open. A dialog the answer opens is offered
    /// next. Play-state dialogs come through [`TickContext::dialog`] instead. Default: `None`.
    fn configuration_dialog(
        &mut self,
        dialog: &crate::dialog::Dialog,
    ) -> Option<crate::dialog::DialogAnswer> {
        let _ = dialog;
        None
    }
}

/// A boxed behaviour is a behaviour (a runner can pick one from its config at run time).
impl<B: Behavior + ?Sized> Behavior for Box<B> {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn interests(&self) -> Interests {
        (**self).interests()
    }
    fn raw_packets(&self, version: GameVersion) -> std::borrow::Cow<'static, [i32]> {
        (**self).raw_packets(version)
    }
    fn start(&mut self, ctx: &mut TickContext<'_>) {
        (**self).start(ctx);
    }
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        (**self).tick(ctx);
    }
    fn running(&self) -> bool {
        (**self).running()
    }
    fn after_tick(&mut self, view: &TickView<'_>) {
        (**self).after_tick(view);
    }
    fn stop(&mut self, reason: &str) {
        (**self).stop(reason);
    }
    fn configuration_dialog(
        &mut self,
        dialog: &crate::dialog::Dialog,
    ) -> Option<crate::dialog::DialogAnswer> {
        (**self).configuration_dialog(dialog)
    }
}

#[path = "engine_creative.rs"]
mod creative;

/// Why [`TickContext::click`] (or opening / closing a window) sent nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClickRefused {
    /// The player is turning: click only while still.
    Turning,
    /// The inventory refused it.
    Inventory(ghast_inventory::ClickError),
    /// The player is dead (vanilla's death screen takes the input until the respawn).
    Dead,
}

impl std::fmt::Display for ClickRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClickRefused::Turning => f.write_str("the player is turning"),
            ClickRefused::Inventory(e) => write!(f, "{e}"),
            ClickRefused::Dead => f.write_str("the player is dead"),
        }
    }
}

impl std::error::Error for ClickRefused {}

/// A click that was sent: match it with [`TickEvents::inventory`]'s `clicks` on a later tick
/// (window id and action number, as the server's confirm carries them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClickTicket {
    /// Window id the click was sent for; -1 when no [`ghast_inventory::ClickResult`] will
    /// follow (the 26.x creative inventory screen, whose packets the server applies as sent).
    pub window_id: i32,
    /// Its action number.
    pub action: i16,
}

impl ClickTicket {
    /// Whether `r` is the result of this click.
    #[must_use]
    pub fn matches(&self, r: &ghast_inventory::ClickResult) -> bool {
        r.window_id == self.window_id && r.action == self.action
    }
}

/// A behaviour that does nothing (the player stands still).
#[derive(Debug, Clone, Copy, Default)]
pub struct Idle;

impl Behavior for Idle {
    fn name(&self) -> &str {
        "idle"
    }

    fn tick(&mut self, _ctx: &mut TickContext<'_>) {}
}

/// A clientbound play packet copied for the behaviour ([`Behavior::raw_packets`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RawInbound {
    /// Packet id (version-specific).
    pub id: i32,
    /// The body after the id, undecoded (a cheap reference-counted copy).
    pub body: bytes::Bytes,
    /// When the frame was decoded from the socket (frames read together share it).
    pub at: Instant,
}

/// A server teleport / correction (`position`) with the poses around it.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct TeleportEvent {
    /// The packet's values as received: absolute or relative per
    /// [`crate::common::teleport_flags`] in `flags`.
    pub teleport: crate::common::Teleport,
    /// What the server had from us just before ([`TickContext::sent`] before the overwrite):
    /// compare with [`TeleportEvent::after`] to see what the server moved / turned us by.
    pub sent_before: Pose,
    /// The client pose just before (it may be ahead of `sent_before` within a tick).
    pub pose_before: Pose,
    /// The pose after applying it (relative fields resolved).
    pub after: Pose,
}

/// Most teleports kept between two behaviour ticks.
const MAX_PENDING_TELEPORTS: usize = 64;

/// Most raw packets kept between two behaviour ticks.
const MAX_PENDING_RAW: usize = 4096;
/// Most entity events kept between two behaviour ticks.
const MAX_PENDING_ENTITY_EVENTS: usize = 4096;
/// Most dialog events kept between two behaviour ticks (the open dialog is always current).
const MAX_PENDING_DIALOGS: usize = 64;
/// Most HUD events kept between two behaviour ticks.
const MAX_PENDING_HUD: usize = 256;
/// Most tab-completion answers kept between two behaviour ticks.
const MAX_PENDING_TABS: usize = 64;

/// What happened since the behaviour's previous tick.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct TickEvents {
    /// Chat messages in arrival order (only with [`Interests::CHAT`]).
    pub chat: Vec<ChatMessage>,
    /// Chat messages dropped because too many piled up while the behaviour was not ticking.
    pub chat_dropped: usize,
    /// The server teleported / corrected the player.
    pub teleported: bool,
    /// Every teleport in arrival order, with the sent pose before it (at most 64 per tick).
    pub teleports: Vec<TeleportEvent>,
    /// A join game packet arrived (first join or a proxy server switch).
    pub joined: bool,
    /// The player respawned or changed dimension.
    pub respawned: bool,
    /// The player died (health reached 0).
    pub died: bool,
    /// Health, food or saturation changed.
    pub health_changed: bool,
    /// The game mode changed.
    pub game_mode_changed: bool,
    /// Inventory / window changes and click results (ghast-inventory).
    pub inventory: ghast_inventory::Events,
    /// Block changes in arrival order (only with [`Interests::BLOCK_UPDATES`]): position and
    /// the version's raw block state (1.8 `id << 4 | meta`, 1.16 the global palette id).
    /// The world already holds them when the behaviour ticks.
    pub block_updates: Vec<(ghast_protocol::BlockPos, u32)>,
    /// Block changes dropped because too many piled up between two behaviour ticks.
    pub block_updates_dropped: usize,
    /// The packets asked for with [`Behavior::raw_packets`], in arrival order (kept while the
    /// behaviour is on hold, like chat).
    pub raw: Vec<RawInbound>,
    /// Raw packets dropped because more than 4096 piled up between two behaviour ticks.
    pub raw_dropped: usize,
    /// The rarely filled lists (effects, hurts, deaths, entity events), behind one pointer: a
    /// tick moves and clears them only when something arrived.
    more: Box<MoreEvents>,
}

impl TickEvents {
    fn clear(&mut self) {
        self.chat.clear();
        self.chat_dropped = 0;
        self.teleported = false;
        self.teleports.clear();
        self.joined = false;
        self.respawned = false;
        self.died = false;
        self.health_changed = false;
        self.game_mode_changed = false;
        if self.more.any {
            *self.more = MoreEvents::default();
        }
        self.inventory = ghast_inventory::Events::default();
        self.block_updates.clear();
        self.block_updates_dropped = 0;
        self.raw.clear();
        self.raw_dropped = 0;
    }

    /// The extra lists for writing (marks them non-empty).
    #[inline]
    fn more(&mut self) -> &mut MoreEvents {
        self.more.any = true;
        &mut self.more
    }

    /// Our status effects: every `entity_effect` / `remove_entity_effect` for us in arrival
    /// order (a re-application with the same values is an `Applied` too), and `Cleared` when a
    /// new player entity drops them (join, respawn). See [`TickContext::effects`].
    #[must_use]
    pub fn effects(&self) -> &[crate::common::EffectEvent] {
        &self.more.effects
    }

    /// We were hurt (1.8 – 1.16.5 the hurt entity statuses for our entity, 26.x its
    /// `damage_event`), in arrival order.
    #[must_use]
    pub fn hurt(&self) -> &[crate::common::Hurt] {
        &self.more.hurt
    }

    /// Player deaths the server announced (ours: it sends them only to the dead player), with
    /// the killer where the version sends one.
    #[must_use]
    pub fn deaths(&self) -> &[crate::common::Death] {
        &self.more.deaths
    }

    /// Entity changes in arrival order (only with [`Interests::ENTITY_EVENTS`] and entity
    /// tracking): spawns (a re-spawn with the same id is a `Removed` then a `Spawned`),
    /// removals, moves, velocity, statuses, [`ghast_entity::Event::Hurt`] (the bot's own
    /// entity included), metadata, riding, pickups. Kept while the behaviour is on hold, at
    /// most 4096.
    #[must_use]
    pub fn entities(&self) -> &[ghast_entity::Event] {
        &self.more.entities
    }

    /// Entity events dropped because more than 4096 piled up between two behaviour ticks.
    #[must_use]
    pub fn entities_dropped(&self) -> usize {
        self.more.entities_dropped
    }

    /// Our item use's steps in order (at most 64 between two behaviour ticks): started by the
    /// right button's key handling, finished by the server (entity status 9), released, or
    /// interrupted (see [`crate::common::UseEvent`]). A use started and ended in the key
    /// handling after the behaviour's tick shows up on the next tick, like
    /// [`TickContext::using_item`].
    #[must_use]
    pub fn item_use(&self) -> &[crate::common::UseEvent] {
        &self.more.item_use
    }

    /// HUD changes in arrival order (only with [`Interests::HUD`]): boss bars, titles, the
    /// action bar, the tab list's header and footer, and the countdowns running out (see
    /// [`crate::hud`]). Kept while the behaviour is on hold, at most 256.
    #[must_use]
    pub fn hud(&self) -> &[crate::hud::HudEvent] {
        &self.more.hud
    }

    /// HUD events dropped because more than 256 piled up between two behaviour ticks.
    #[must_use]
    pub fn hud_dropped(&self) -> usize {
        self.more.hud_dropped
    }

    /// The server's answers to tab-completion requests ([`TickContext::tab_complete`]), in
    /// arrival order (at most 64 between two behaviour ticks).
    #[must_use]
    pub fn tab_completions(&self) -> &[crate::hud::TabCompletion] {
        &self.more.tabs
    }
}

/// The rarely filled event lists of [`TickEvents`].
#[derive(Debug, Clone, Default, PartialEq)]
struct MoreEvents {
    /// Something was written since the last clear.
    any: bool,
    effects: Vec<crate::common::EffectEvent>,
    hurt: Vec<crate::common::Hurt>,
    deaths: Vec<crate::common::Death>,
    entities: Vec<ghast_entity::Event>,
    entities_dropped: usize,
    item_use: Vec<crate::common::UseEvent>,
    hud: Vec<crate::hud::HudEvent>,
    hud_dropped: usize,
    tabs: Vec<crate::hud::TabCompletion>,
}

/// Queues a HUD event for the behaviour's next tick.
fn push_hud(ev: &mut TickEvents, e: crate::hud::HudEvent) {
    let m = ev.more();
    if m.hud.len() < MAX_PENDING_HUD {
        m.hud.push(e);
    } else {
        m.hud_dropped += 1;
    }
}

// The HUD's paths are out of line and cold, so the packet handler and the tick stay as small
// (and as inlinable) as without the HUD when it is off and no tab completion is pending.

/// A chat message with the HUD on: an action bar message (1.8 – 1.16.5 chat position 2, 26.x
/// overlay system messages: `setOverlayMessage`) goes to the HUD; returns the message when the
/// behaviour wants chat too.
#[cold]
#[inline(never)]
fn hud_chat(c: &mut Core, m: ChatMessage) -> Option<ChatMessage> {
    if let Some(h) = &mut c.hud {
        if m.position == crate::common::ChatPosition::ActionBar {
            let t = match &m.rendered {
                Some(r) => crate::hud::Text::from_text(r.clone()),
                None => crate::hud::Text::from_json(m.json.clone()),
            };
            let ev = &mut c.pending;
            h.action_bar_op(t, |e| push_hud(ev, e));
        }
        if !c.chat_events {
            return None;
        }
    }
    Some(m)
}

/// The HUD packets (boss bars, titles, action bar, tab list) and tab-completion answers.
#[cold]
#[inline(never)]
fn hud_packet(c: &mut Core, p: Inbound) {
    match p {
        Inbound::BossBar(op) => {
            if let Some(h) = &mut c.hud {
                let ev = &mut c.pending;
                if !h.boss_bar_op(op, |e| push_hud(ev, e)) {
                    log::debug!(
                        "[{}] t{} update of an unknown boss bar",
                        c.opts.name,
                        c.tick
                    );
                }
            }
        }
        Inbound::Title(op) => {
            if let Some(h) = &mut c.hud {
                let ev = &mut c.pending;
                h.title_op(op, |e| push_hud(ev, e));
            }
        }
        Inbound::ActionBar(t) => {
            if let Some(h) = &mut c.hud {
                let ev = &mut c.pending;
                h.action_bar_op(t, |e| push_hud(ev, e));
            }
        }
        Inbound::TabList { header, footer } => {
            if let Some(h) = &mut c.hud {
                let ev = &mut c.pending;
                h.tab_list(header, footer, |e| push_hud(ev, e));
            }
        }
        Inbound::TabComplete(r) => {
            let t = c.tabs.answer(r);
            let m = c.pending.more();
            if m.tabs.len() < MAX_PENDING_TABS {
                m.tabs.push(t);
            }
        }
        _ => {}
    }
}

/// `Gui.tick` while a title or the action bar counts down.
#[cold]
#[inline(never)]
fn hud_countdown(h: &mut crate::hud::Hud, ev: &mut TickEvents) {
    h.tick(|e| push_hud(ev, e));
}

/// Tunables of the core.
#[derive(Debug, Clone)]
pub(crate) struct CoreOptions {
    pub name: Arc<str>,
    /// The version's capability row (the core asks it instead of comparing versions).
    pub caps: &'static Capabilities,
    pub settings: ClientSettings,
    pub brand: Option<String>,
    pub sensitivity: f32,
    pub silent_hold: Duration,
    pub inventory: ghast_inventory::Version,
    /// Keep the look still on a tick that dug / placed when the turn would take the
    /// crosshair off the clicked block (Grim RotationPlace re-checks with the next look).
    pub hold_turn_on_action: bool,
    /// Accept server resource packs the server requires (optional ones are declined).
    pub accept_required_packs: bool,
    /// Entities push the player (vanilla: on; off is the non-vanilla opt-in of
    /// [`crate::Client::entity_push`]).
    pub entity_push: bool,
    /// The rotation's cap per tick (yaw, pitch degrees; [`crate::Client::turn_rate`]).
    pub turn_rate: (f64, f64),
    /// A screen releases the movement keys (vanilla; [`crate::Client::gui_releases_keys`]).
    pub gui_releases_keys: bool,
}

/// Client state shared by the connection and the behaviour context.
#[derive(Debug)]
pub(crate) struct Core {
    opts: CoreOptions,
    tick: u64,
    entity_id: i32,
    joined: bool,
    teleported_once: bool,
    ready: bool,
    pose: Pose,
    sent: Pose,
    rotation: Rotation,
    aimed: bool,
    controls: Controls,
    health: Health,
    /// The world's clocks (`update_time`) and the network id of the dimension's day clock.
    clocks: crate::common::Clocks,
    day_clock: Option<i32>,
    dead: bool,
    abilities: Abilities,
    game_mode: GameMode,
    held_slot: u8,
    sent_slot: u8,
    /// The server set the held slot since the last slot sync (its echo is due).
    slot_from_server: bool,
    open_window: i32,
    dimension: String,
    respawn_screen: bool,
    pending: TickEvents,
    current: TickEvents,
    out: Vec<Outbound>,
    last_inbound: Option<Instant>,
    silent: bool,
    quit: Option<String>,
    status: String,
    hands: Hands,
    buttons: Buttons,
    /// Inventory and windows (ghast-inventory).
    inv: ghast_inventory::Inventory,
    /// The look changed in the last movement step (window clicks need a still player).
    turned: bool,
    /// Our active status effects: id → amplifier.
    effects: std::collections::BTreeMap<i8, i8>,
    /// Our active status effects with durations ([`TickContext::effects`]).
    active_effects: Vec<crate::common::ActiveEffect>,
    /// The world's spawn point (`spawn_position`).
    spawn_point: Option<crate::common::SpawnPoint>,
    /// The tick of our last hurt (status or damage event; [`TickContext::last_hurt_tick`]).
    last_hurt: Option<u64>,
    /// The scoreboard teams (with [`Interests::TEAMS`]).
    teams: Option<Box<crate::teams::Teams>>,
    /// The HUD (with [`Interests::HUD`]).
    hud: Option<Box<crate::hud::Hud>>,
    /// Chat messages are reported ([`Interests::CHAT`]; read only while the HUD is on, which
    /// decodes action bar chat for itself).
    chat_events: bool,
    /// Tab-completion requests and their answers.
    tabs: crate::hud::TabCompleter,
    /// Aqua affinity on the helmet (dig speed under water).
    aqua_affinity: bool,
    /// Blocks broken on the client this tick (predicted air until the server answers).
    broken_now: Vec<ghast_protocol::BlockPos>,
    /// The crosshair pick's entity list (kept to reuse the allocation).
    pick: PickList,
    /// Flight wanted by the behaviour this tick ([`TickContext::set_flying`]).
    want_flying: Option<bool>,
    /// Turns held back because they would have moved the crosshair off a clicked block.
    held_turns: u64,
    /// Arm swings (main and off hand) written in finished ticks.
    swings: u64,
    /// 1.21.4+ level loading: the server said the level's chunks are coming (game event 13).
    level_load_started: bool,
    /// 1.21.4+: `player_loaded` was sent for the current level.
    client_loaded: bool,
    /// 1.19.3+ signed chat: a chat session is ready to be announced (`setKeyPair`).
    chat_session_due: bool,
    /// 1.21.4+: this tick sent `player_loaded` (no mouse turn on it).
    gate_tick: bool,
    /// Test hook: the level-load gate's "section compiled" / "timed out" inputs.
    #[cfg(test)]
    test_gate: Option<(bool, bool)>,
    /// Ticks spent waiting for the level (vanilla lets the player in after 30 s).
    load_wait: u32,
    /// Consecutive ticks the 3x3 columns around the player have been loaded (vanilla compiles
    /// the player's section only then, and sees it compiled a tick later at the earliest).
    near_loaded: u8,
    /// Time origin for nanosecond timestamps (chunk batch timing).
    origin: Instant,
    /// Entities push the player ([`TickContext::set_entity_push`]).
    entity_push: bool,
    /// The switch as the sim has it.
    entity_push_sim: bool,
    /// The dialog open now (26.1+ `show_dialog`).
    dialog: Option<Arc<crate::dialog::Dialog>>,
    /// The keys held in the first movement step of the own inventory screen opened last
    /// ([`Capabilities::own_inventory_passes_keys`]; still released until let go once).
    screen_keys: Option<Controls>,
    /// Dialog events since the behaviour's last tick, and those of its current tick (kept out
    /// of [`TickEvents`]: almost always empty, they cost nothing per tick this way).
    dialogs_pending: Vec<crate::dialog::DialogEvent>,
    dialogs: Vec<crate::dialog::DialogEvent>,
    /// The wire's block-prediction sequence after the last packets written (1.19+).
    sequence: Option<i32>,
    /// Test hook: this tick's look, set instead of a rotation step.
    #[cfg(test)]
    forced_look: Option<(f32, f32)>,
    /// 1.9+: our `attack_speed` attribute as the server synced it (the attack strength).
    /// The held slot and its server write count when the item use in progress was first
    /// seen ([`Capabilities::use_stop`]): use serial, then the hand's slot (255: off hand)
    /// and its server write count, or (0, item id).
    /// 1.9+: the held stack's (item, damage) as the last player tick saw it (the attack
    /// cooldown resets when it changes, [`Capabilities::cooldown_reset`]).
    cooldown_held: (i32, i16),
    use_mark: Option<(u32, u8, u16)>,
    /// 1.8: the head yaw the last movement step left (the key handling's pick turns with it,
    /// [`Capabilities::pick_head_yaw`]); `None` before the first step.
    head_yaw: Option<f32>,
    attack_speed: f64,
}

/// Behaviour bookkeeping of the engine.
#[derive(Debug, Default)]
struct BehaviorState {
    started: bool,
    failed: bool,
    /// The behaviour reported [`Behavior::running`] `false`.
    done: bool,
}

/// The core plus the behaviour's lifecycle.
#[derive(Debug)]
pub(crate) struct Engine<S> {
    pub core: Core,
    pub sim: S,
    state: BehaviorState,
}

impl Core {
    /// Stamps the entity store's clock for the packets that arrive before the next tick (the
    /// tick in which the behaviour sees them).
    #[inline]
    fn stamp_entities(&self, sim: &mut (impl Sim + ?Sized)) {
        if let Some(s) = sim.entities_mut() {
            s.set_tick(self.tick + 1);
        }
    }

    fn new(opts: CoreOptions) -> Self {
        let rotation =
            Rotation::new(opts.sensitivity).with_turn_rate(opts.turn_rate.0, opts.turn_rate.1);
        // a version module exists only with its feature, which enables its inventory
        let inv = ghast_inventory::Inventory::new(opts.inventory)
            .expect("the version's feature enables its ghast-inventory feature");
        let entity_push = opts.entity_push;
        Core {
            opts,
            tick: 0,
            entity_id: 0,
            joined: false,
            teleported_once: false,
            ready: false,
            pose: Pose::default(),
            sent: Pose::default(),
            rotation,
            aimed: false,
            controls: Controls::default(),
            health: Health::default(),
            clocks: crate::common::Clocks::default(),
            day_clock: None,
            dead: false,
            abilities: Abilities::default(),
            game_mode: GameMode::default(),
            held_slot: 0,
            sent_slot: 0,
            slot_from_server: false,
            open_window: 0,
            dimension: String::new(),
            respawn_screen: true,
            pending: TickEvents::default(),
            current: TickEvents::default(),
            out: Vec::with_capacity(16),
            last_inbound: None,
            silent: false,
            quit: None,
            status: String::new(),
            hands: Hands::default(),
            buttons: Buttons::default(),
            inv,
            turned: false,
            effects: std::collections::BTreeMap::new(),
            active_effects: Vec::new(),
            spawn_point: None,
            last_hurt: None,
            teams: None,
            hud: None,
            chat_events: true,
            tabs: crate::hud::TabCompleter::default(),
            cooldown_held: (-1, 0),
            use_mark: None,
            head_yaw: None,
            attack_speed: 4.0,
            aqua_affinity: false,
            broken_now: Vec::new(),
            pick: PickList::default(),
            want_flying: None,
            held_turns: 0,
            swings: 0,
            level_load_started: false,
            client_loaded: false,
            chat_session_due: false,
            gate_tick: false,
            #[cfg(test)]
            test_gate: None,
            load_wait: 0,
            near_loaded: 0,
            origin: Instant::now(),
            entity_push,
            entity_push_sim: entity_push,
            dialog: None,
            screen_keys: None,
            dialogs_pending: Vec::new(),
            dialogs: Vec::new(),
            sequence: None,
            #[cfg(test)]
            forced_look: None,
        }
    }

    /// A new client player entity (join, respawn): `lastReported*` zero, nothing held down,
    /// waiting for the server's position.
    fn reset_player(&mut self, why: &str) {
        self.teleported_once = false;
        self.ready = false;
        self.pose = Pose::default();
        self.sent = Pose::default();
        self.controls = Controls::default();
        self.aimed = false;
        self.open_window = 0;
        self.dead = false;
        self.hands.reset();
        self.buttons = Buttons::default();
        self.effects.clear();
        if !self.active_effects.is_empty() {
            self.active_effects.clear();
            self.pending
                .more()
                .effects
                .push(crate::common::EffectEvent::Cleared);
        }
        self.last_hurt = None;
        // A new level waits for its chunks again (1.21.4+ LevelLoadTracker).
        self.level_load_started = false;
        self.client_loaded = false;
        self.load_wait = 0;
        self.near_loaded = 0;
        log::debug!(
            "[{}] t{} {why}: waiting for the server position",
            self.opts.name,
            self.tick
        );
    }

    /// The last inbound time in nanoseconds from the core's origin.
    fn now_nanos(&self) -> i64 {
        self.last_inbound.map_or(0, |t| {
            t.saturating_duration_since(self.origin).as_nanos() as i64
        })
    }

    fn column_loaded(&self, world: &dyn WorldView) -> bool {
        // BlockPos(posX, 0, posZ) floors the coordinates.
        let cx = (self.pose.pos.x.floor() as i64 >> 4) as i32;
        let cz = (self.pose.pos.z.floor() as i64 >> 4) as i32;
        world.is_column_loaded(cx, cz)
    }

    /// The player's column and its 8 neighbours are loaded (`RenderSection.hasAllNeighbors`:
    /// the condition for vanilla's first compile of the player's section).
    fn neighbourhood_loaded(&self, world: &dyn WorldView) -> bool {
        let cx = (self.pose.pos.x.floor() as i64 >> 4) as i32;
        let cz = (self.pose.pos.z.floor() as i64 >> 4) as i32;
        (-1..=1).all(|dx| (-1..=1).all(|dz| world.is_column_loaded(cx + dx, cz + dz)))
    }
}

/// The held stack's dig / use facts.
fn held_item<W: Sim + ?Sized>(
    inv: &ghast_inventory::Inventory,
    sim: &W,
) -> Option<hands::HeldItem> {
    let s = inv.held()?;
    let id = u16::try_from(s.id()).ok()?;
    let count = u8::try_from(s.count().clamp(0, 255)).unwrap_or(0);
    Some(sim.item_use_facts(s, false, sim.held_item(id, count, efficiency(s))))
}

/// Whether a use of each hand's stack puts it on (armor, elytra): only with the right button
/// down, out of the key handling's hot path.
#[inline(never)]
fn use_equips(
    c: &Core,
    creative: bool,
    held: &mut Option<hands::HeldItem>,
    off_held: &mut Option<hands::HeldItem>,
) {
    let swings = c.opts.caps.use_equip_swings;
    for (h, off) in [(held, false), (off_held, true)] {
        if let Some(h) = h.as_mut() {
            h.equips = c.inv.use_equips(off, creative);
            h.equip_swings = swings;
        }
    }
}

/// `interactItem`'s equip on the client (see [`ghast_inventory::Inventory::equip_from_hand`]).
#[cold]
#[inline(never)]
fn equip_from_hand(inv: &mut ghast_inventory::Inventory, off_hand: bool, creative: bool) {
    inv.equip_from_hand(off_hand, creative);
}

/// Moves the hands' item use steps into the behaviour's events.
#[cold]
#[inline(never)]
fn take_use_events(c: &mut Core) {
    c.current.more().item_use.append(&mut c.hands.use_events);
}

/// Whether rays hit the entity (`Entity.collides`): living entities, players,
/// paintings and the solid objects (boats, minecarts, TNT, falling blocks, item frames, armor
/// stands, leash knots, end crystals); not items, orbs, projectiles.
fn collidable(e: &ghast_entity::Entity) -> bool {
    use ghast_entity::{EntityClass, EntityType};
    match e.class() {
        EntityClass::Player | EntityClass::Mob | EntityClass::Painting => true,
        EntityClass::Item | EntityClass::ExperienceOrb => false,
        EntityClass::Object => match e.entity_type() {
            // 63: the large fireball (`EntityFireball.canBeCollidedWith`; small fireballs and
            // wither skulls are not).
            EntityType::LegacyObject(t) => {
                matches!(t, 1 | 10 | 50 | 51 | 63 | 70 | 71 | 77 | 78)
            }
            #[cfg(feature = "v1_16_5")]
            EntityType::Registry(_) => {
                ghast_entity::v1_16_5::info(e.entity_type()).is_some_and(|i| {
                    matches!(
                        i.name,
                        "boat"
                            | "fireball"
                            | "tnt"
                            | "end_crystal"
                            | "falling_block"
                            | "item_frame"
                            | "leash_knot"
                            | "armor_stand"
                            | "shulker_bullet"
                    ) || i.name.contains("minecart")
                })
            }
            _ => false,
        },
        // A class added for a newer version: not targetable until it is classified here.
        _ => false,
    }
}

/// 1.8 – 1.16.5: whether the crosshair pick can hit `e` (rays hit it, not a spectator) and its
/// targeting margin from the type's size table.
pub(crate) fn legacy_pick_margin(
    ents: &ghast_entity::Entities,
    e: &ghast_entity::Entity,
) -> Option<f32> {
    let spectator = e.is_player()
        && ents
            .player_info(&e.uuid())
            .is_some_and(|p| p.game_mode == 3);
    (collidable(e) && !spectator).then(|| e.targeting_margin())
}

/// The pickable entities near the eyes as the oracle-proven crosshair pick takes them, with
/// each one's id and position alongside (empty without an entity tracker).
#[derive(Debug, Default)]
struct PickList {
    entities: Vec<ghast_physics::pick::PickEntity>,
    ids: Vec<(i32, Vec3)>,
    /// 1.8 / 1.12: each entry's `Entity::search_order` (the pick visits them in that order).
    order: Vec<(i32, i32, i32, u32)>,
}

impl PickList {
    /// Fills the list: tracked entities within 16 blocks of `eyes` (vanilla's search box only
    /// drops entities the ray cannot hit, so this radius loses none) that the version's pick can
    /// hit ([`Sim::pick_margin`]), not ourselves.
    fn fill(&mut self, w: &(impl Sim + ?Sized), caps: &Capabilities, eyes: Vec3) {
        self.entities.clear();
        self.ids.clear();
        self.order.clear();
        if let Some(ents) = w.entities() {
            self.fill_from(w, ents, caps, eyes);
        }
    }

    #[inline(never)]
    fn fill_from(
        &mut self,
        w: &(impl Sim + ?Sized),
        ents: &ghast_entity::Entities,
        caps: &Capabilities,
        eyes: Vec3,
    ) {
        use ghast_entity::Entity;
        let me = ents.self_id();
        let root = |mut id: i32| {
            for _ in 0..16 {
                match ents.get(id).and_then(Entity::vehicle) {
                    Some(v) => id = v,
                    None => break,
                }
            }
            id
        };
        let riding = ents.me().and_then(Entity::vehicle);
        let my_root = me.map(root);
        for e in ents.iter() {
            // The drawn position and box: what vanilla's pick tests (interpolated with the
            // tracker's client view, else the server position).
            let p = e.drawn_position();
            let d = [p[0] - eyes.x, p[1] - eyes.y, p[2] - eyes.z];
            if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > 16.0 * 16.0 {
                continue;
            }
            let Some(pick_radius) = w.pick_margin(e) else {
                continue;
            };
            let Some(b) = e.drawn_bounding_box() else {
                continue;
            };
            // 1.8: the vehicle we sit on; 1.9+: anything with our root vehicle.
            let same_root_vehicle = if caps.entity_pick_root_vehicle {
                my_root.is_some_and(|r| root(e.id()) == r)
            } else {
                riding == Some(e.id())
            };
            self.entities.push(ghast_physics::pick::PickEntity {
                bb: ghast_physics::math::Aabb::new(b[0], b[1], b[2], b[3], b[4], b[5]),
                pick_radius,
                same_root_vehicle,
            });
            self.ids.push((e.id(), Vec3::new(p[0], p[1], p[2])));
            if let Some(o) = w.search_order(e) {
                self.order.push(o);
            }
        }
        // The vanilla search order (chunks, sections, list order), not the store's: an eye
        // inside one box and a ray through another pick by it.
        if self.entities.len() > 1 && self.order.len() == self.entities.len() {
            self.sort();
        }
    }

    #[cold]
    #[inline(never)]
    fn sort(&mut self) {
        let mut idx: Vec<usize> = (0..self.entities.len()).collect();
        idx.sort_unstable_by_key(|&i| self.order[i]);
        self.entities = idx.iter().map(|&i| self.entities[i]).collect();
        self.ids = idx.iter().map(|&i| self.ids[i]).collect();
    }

    /// The pick result as the hands take it: the block (none when an entity is in front or
    /// beyond the 3-block limit) and the entity.
    fn split(&self, t: Crosshair, eyes: Vec3) -> (Option<BlockHit>, Option<hands::EntityHit>) {
        match t {
            Crosshair::Block(b) => (b, None),
            Crosshair::Entity { index, hit } => {
                let (id, entity_pos) = self.ids[index];
                let d = [hit.x - eyes.x, hit.y - eyes.y, hit.z - eyes.z];
                let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                (
                    None,
                    Some(hands::EntityHit {
                        id,
                        hit,
                        entity_pos,
                        distance,
                        interact: [(hands::Interact::NotHandled, hands::InteractEffect::None); 2],
                    }),
                )
            }
        }
    }
}

/// The player's box at `pos` for the pick's entity search (standing 0.6 x 1.8: the search
/// box only filters out entities the ray cannot reach, so the pose's exact box is not needed).
fn pick_box(pos: Vec3) -> ghast_physics::math::Aabb {
    let h = f64::from(0.6f32 / 2.0);
    ghast_physics::math::Aabb::new(
        pos.x - h,
        pos.y,
        pos.z - h,
        pos.x + h,
        pos.y + f64::from(1.8f32),
        pos.z + h,
    )
}

/// The off-hand stack's facts (1.9+).
fn off_held_item<W: Sim + ?Sized>(
    inv: &ghast_inventory::Inventory,
    sim: &W,
) -> Option<hands::HeldItem> {
    let s = inv.offhand()?;
    let id = u16::try_from(s.id()).ok()?;
    let count = u8::try_from(s.count().clamp(0, 255)).unwrap_or(0);
    Some(sim.item_use_facts(s, true, sim.held_item(id, count, 0)))
}

/// The movement keys of this tick's step: [`Controls::NONE`] while dead (`isMovementBlocked`
/// at health 0; the death screen released the keys) and, unless switched off
/// ([`crate::Client::gui_releases_keys`]), while a screen is open (a window, the player
/// inventory, a dialog: `setScreen` releases every key and the screen takes the keyboard;
/// 1.16.5's own inventory passes the keys pressed while it is open, [`screen_controls`]).
#[inline]
fn movement_controls(c: &mut Core) -> Controls {
    if c.dead {
        Controls::NONE
    } else if c.opts.gui_releases_keys && (c.inv.gui_open() || c.dialog.is_some()) {
        screen_controls(c)
    } else {
        c.controls
    }
}

/// The keys of a step with a screen open: none, except on the own inventory screen of a
/// version whose screen passes key events ([`Capabilities::own_inventory_passes_keys`]):
/// the keys held when it opened stay released (`KeyBinding.unpressAll`; the screen gets no
/// new press of them) until the behaviour lets go of them once, every key pressed after that
/// applies. Key repeats of a key held through the opening (the OS repeats a held key after
/// its repeat delay) are not modelled: such a key stays released, a possible input.
#[cold]
#[inline(never)]
fn screen_controls(c: &mut Core) -> Controls {
    if !c.opts.caps.own_inventory_passes_keys || !c.inv.inventory_open() || c.dialog.is_some() {
        return Controls::NONE;
    }
    let keys = c.controls;
    let held = c.screen_keys.get_or_insert(keys);
    // A key let go of leaves the held set: its next press passes through.
    let still = |h: bool, k: bool| h && k;
    *held = Controls {
        forward: still(held.forward, keys.forward),
        back: still(held.back, keys.back),
        left: still(held.left, keys.left),
        right: still(held.right, keys.right),
        jump: still(held.jump, keys.jump),
        sneak: still(held.sneak, keys.sneak),
        sprint: still(held.sprint, keys.sprint),
    };
    Controls {
        forward: keys.forward && !held.forward,
        back: keys.back && !held.back,
        left: keys.left && !held.left,
        right: keys.right && !held.right,
        jump: keys.jump && !held.jump,
        sneak: keys.sneak && !held.sneak,
        sprint: keys.sprint && !held.sprint,
    }
}

/// What an item use in the air the version's rules decided changes on the client (no packet;
/// the server's block and slot updates follow): the blocks it set and the hand's stack. A stack
/// it gave that does not fit is dropped: vanilla's drop swings the main hand right after the
/// `use_item` packet.
#[cold]
#[inline(never)]
fn air_used(c: &mut Core, sim: &mut (impl Sim + ?Sized)) {
    let used = std::mem::take(&mut c.hands.air_used);
    // (in order: the main hand's, then the off hand's; a later drop swing goes after an
    // earlier one)
    let mut shift = 0;
    for (off_hand, k, a) in used {
        shift += air_used_one(c, sim, off_hand, k as usize + shift, a);
    }
}

/// The swing packet of an attack or a dig click: the main-hand swing, 26.3's `punch`.
#[inline]
fn attack_swing(caps: &crate::version::Capabilities) -> Outbound {
    if caps.sends_punch {
        Outbound::Punch
    } else {
        Outbound::Swing
    }
}

/// One hand's [`air_used`]; returns the packets it inserted.
fn air_used_one(
    c: &mut Core,
    sim: &mut (impl Sim + ?Sized),
    off_hand: bool,
    k: usize,
    a: crate::sim::predict::AirUse,
) -> usize {
    use crate::sim::predict::HandChange;
    if let Some(blocks) = a.blocks.as_deref()
        && !blocks.is_empty()
    {
        sim.air_use_sent(blocks);
    }
    match a.hand {
        HandChange::Keep => {}
        HandChange::UseOne => {
            if off_hand {
                c.inv.consume_offhand(1);
            } else {
                c.inv.consume_held(1);
            }
        }
        HandChange::Empty => c.inv.set_hand(off_hand, None),
        HandChange::Replace(s) => c.inv.set_hand(off_hand, Some(s)),
        HandChange::Exchange {
            output,
            creative_keeps,
        } => {
            let creative = c.abilities.creative_mode();
            if c.inv
                .exchange_hand(off_hand, output, creative, creative_keeps)
            {
                if !c.opts.caps.sends_swing {
                    // 26.3: the hand animation only
                    return 0;
                }
                let at = (k + 1).min(c.out.len());
                c.out.insert(at, Outbound::Swing);
                return 1;
            }
        }
        HandChange::ExchangeLegacy { output } => {
            // (a stack that does not fit is dropped without a swing)
            let _ = c.inv.exchange_hand(off_hand, output, false, false);
        }
    }
    0
}

/// `PlayerEntity.attack` on the client for this tick's attacks, in order: a hit the client
/// counts as landed ([`Sim::attack_hurts`]) with knockback slows the player
/// ([`Sim::attack_slow`]). The knockback is the held item's enchantment level (up to 1.16.5;
/// the client's is 0 on 26.x, see [`Capabilities::attack_knockback_enchantment`]) plus one
/// for a sprint attack, which 1.9+ grants only at full strength (cooldown above 0.9).
#[cold]
#[inline(never)]
fn attack_effects(c: &mut Core, sim: &mut (impl Sim + ?Sized)) {
    let caps = c.opts.caps;
    let knockback = if caps.attack_knockback_enchantment {
        c.inv.held().map_or(0, |s| i32::from(knockback(s)))
    } else {
        0
    };
    let attacks = std::mem::take(&mut c.hands.attacks);
    for &(id, ticks) in &attacks {
        let hurts = sim
            .entities()
            .and_then(|t| t.get(id))
            .is_some_and(|e| sim.attack_hurts(e));
        if !hurts {
            continue;
        }
        let sprint_bonus =
            !caps.combat_1_9 || hands::attack_strength_at(ticks, c.attack_speed) > 0.9;
        sim.attack_slow(id, c.pose.yaw, knockback, sprint_bonus);
        // ItemStack.onEntityHit on a living target (another player on the client).
        let living = sim
            .entities()
            .and_then(|t| t.get(id))
            .is_some_and(ghast_entity::Entity::is_player);
        if living && c.game_mode != GameMode::Creative {
            hit_durability(c, id);
        }
    }
    // The list keeps its capacity for the next attacks.
    c.hands.attacks = attacks;
    c.hands.attacks.clear();
}

/// 1.8 / 1.12 `Item.postHit` of the held stack after a hit on a living entity: a sword loses 1,
/// an axe, pickaxe or shovel 2 (1.12: a hoe 1) on the client. Unbreaking rolls a random number:
/// then the server's slot update brings the damage.
#[cold]
#[inline(never)]
fn hit_durability(c: &mut Core, target: i32) {
    use ghast_inventory::ItemKind as K;
    let v = c.inv.version();
    let Some(s) = c.inv.held() else {
        return;
    };
    if !matches!(
        v,
        ghast_inventory::Version::V1_8 | ghast_inventory::Version::V1_12
    ) || enchant_level(s, 34, "minecraft:unbreaking") > 0
    {
        return;
    }
    let points = match s.kind(v) {
        K::Sword => 1,
        K::Axe | K::Pickaxe | K::Shovel => 2,
        K::Hoe if v == ghast_inventory::Version::V1_12 => 1,
        _ => return,
    };
    if !c.inv.damage_held(points) {
        return;
    }
    // A right click later in the same key handling sends the worn stack (1.8 block_place).
    let held = c.inv.held().cloned();
    let at = c.out.iter().position(|o| {
        matches!(o, Outbound::UseEntity { target: t, action: crate::common::EntityUse::Attack, .. } if *t == target)
    });
    if let Some(at) = at {
        for o in &mut c.out[at + 1..] {
            match o {
                Outbound::UseItem {
                    held: h,
                    off_hand: false,
                }
                | Outbound::Place {
                    held: h,
                    off_hand: false,
                    ..
                }
                | Outbound::PlaceInside {
                    held: h,
                    off_hand: false,
                    ..
                } => h.clone_from(&held),
                _ => {}
            }
        }
    }
}

/// Our finished use of a food (entity status 9): the client eats it itself
/// (`HungerManager.eat` in the item's finish), before the server's health update.
#[cold]
#[inline(never)]
fn finish_food(c: &mut Core) {
    if let Some((false, item)) = c.hands.use_item()
        && let Some(p) = crate::sim::food_points(c.opts.caps.data, item)
    {
        c.health.food = (c.health.food + i32::from(p)).min(20);
    }
}

/// The client's own `onItemUseFinish` at the server's finish (1.8 – 1.16.5, not in creative
/// mode), on the used hand's stack before the server's `set_slot` (which can come a tick
/// later; a restarted use's 1.8 `block_place` carries the new stack): a food loses one item,
/// a potion, a milk bucket or a stew (1.16.5: also a honey bottle) becomes its container.
/// Not modelled: the second potion bottle a stack of several adds to the inventory.
fn finish_consumes(c: &mut Core) {
    let Some((off_hand, item)) = c.hands.use_item() else {
        return;
    };
    let stack = if off_hand {
        c.inv.offhand()
    } else {
        c.inv.held()
    };
    if c.game_mode == GameMode::Creative
        || !stack.is_some_and(|s| u16::try_from(s.id()) == Ok(item))
    {
        return;
    }
    if let Some(container) = finish_container(c.opts.caps.data, item) {
        c.inv.finish_into(off_hand, container);
    } else if crate::sim::food_points(c.opts.caps.data, item).is_some() {
        if off_hand {
            c.inv.consume_offhand(1);
        } else {
            c.inv.consume_held(1);
        }
    }
}

/// The client's own stack changes of the key handling's clicks this tick (packets from
/// `first` on): item uses and releases, and an entity click's effect on its hand.
#[cold]
#[inline(never)]
fn click_stack_effects(c: &mut Core, first: usize, entity: Option<hands::EntityHit>) {
    predict_use_effects(c, first);
    let Some(e) = entity else { return };
    // Each hand whose interact packet went out (1.9+ tries the off hand after a main hand
    // that was not handled).
    let mut clicked = [false; 2];
    for o in &c.out[first..] {
        if let Outbound::UseEntity {
            target,
            action: crate::common::EntityUse::Interact,
            off_hand,
            ..
        } = o
            && *target == e.id
        {
            clicked[usize::from(*off_hand)] = true;
        }
    }
    for (k, off_hand) in [(0, false), (1, true)] {
        let fx = e.interact[k].1;
        if clicked[k] && fx != hands::InteractEffect::None {
            interact_effect(c, off_hand, fx);
        }
    }
}

/// The client's own stack changes of this tick's item uses and releases (no packet; 1.8 –
/// 1.16.5, not in creative mode): a thrown snowball, egg, bottle o' enchanting or splash /
/// lingering potion (1.8: also an ender pearl) loses one item from its hand; a bow shot
/// released after at least 3 ticks of drawing takes one point of damage (1.8; 1.12 and
/// 1.16.5 damage it on the server only). Not modelled: the arrow taken from the inventory, ender
/// pearls on 1.12+ (their cooldown), Unbreaking.
fn predict_use_effects(c: &mut Core, first: usize) {
    if c.game_mode == GameMode::Creative {
        return;
    }
    let data = c.opts.caps.data;
    for k in first..c.out.len() {
        let Outbound::UseItem {
            held: Some(s),
            off_hand,
        } = &c.out[k]
        else {
            continue;
        };
        if thrown(data, s) {
            let off = *off_hand;
            if off {
                c.inv.consume_offhand(1);
            } else {
                c.inv.consume_held(1);
            }
        }
    }
    if let Some((false, item, ticks)) = c.hands.released_use()
        && ticks >= 3
        && bow_damaged_on_client(data, item)
    {
        c.inv.damage_held(1);
    }
}

/// The client-side answer per hand to a right click on the entity `id`
/// ([`crate::interact::outcome`]). Out of line: it runs only on a tick that clicks an entity,
/// and inlined it makes the plain tick slower.
#[cold]
#[inline(never)]
fn entity_click(
    c: &Core,
    ents: &ghast_entity::Entities,
    id: i32,
) -> [(hands::Interact, hands::InteractEffect); 2] {
    let item = |s: Option<&ghast_inventory::Stack>| {
        s.and_then(|s| Some((u16::try_from(s.id()).ok()?, s.damage())))
    };
    let inv_v = c.opts.inventory;
    let named =
        |s: Option<&ghast_inventory::Stack>| s.is_some_and(|s| s.custom_name(inv_v).is_some());
    crate::interact::outcome(
        ents,
        c.opts.caps.protocol,
        id,
        &c.opts.name,
        c.game_mode == GameMode::Spectator,
        c.pose.sneaking,
        c.game_mode == GameMode::Creative,
        [item(c.inv.held()), item(c.inv.offhand())],
        [named(c.inv.held()), named(c.inv.offhand())],
    )
}

/// An entity click's change of the clicking hand's stack (no packet).
#[cold]
#[inline(never)]
fn interact_effect(c: &mut Core, off_hand: bool, fx: hands::InteractEffect) {
    use hands::InteractEffect as Fx;
    match fx {
        Fx::None => {}
        Fx::Take if off_hand => {
            c.inv.consume_offhand(1);
        }
        Fx::Take => {
            c.inv.consume_held(1);
        }
        Fx::Damage if !off_hand => {
            c.inv.damage_held(1);
        }
        Fx::Damage => {}
        Fx::IntoMilk => {
            if let Some(milk) = milk_bucket(c.opts.caps.data) {
                c.inv.finish_into(off_hand, milk);
            }
        }
        Fx::Into(item) => {
            c.inv.finish_into(off_hand, i32::from(item));
        }
    }
}

/// The milk bucket's raw item id.
fn milk_bucket(data: crate::version::DataSet) -> Option<i32> {
    #[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    use crate::version::DataSet;
    match data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => Some(335),
        #[cfg(feature = "v1_12_2")]
        DataSet::V1_12 => Some(335),
        #[cfg(feature = "v1_16_5")]
        DataSet::V1_16_5 => {
            ghast_data::v1_16_5::Item::from_name("milk_bucket").map(|i| i32::from(i.id()))
        }
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

/// An item whose use throws it (and takes it from the stack on the client).
fn thrown(data: crate::version::DataSet, s: &ghast_inventory::Stack) -> bool {
    #[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    use crate::version::DataSet;
    let Ok(id) = u16::try_from(s.id()) else {
        return false;
    };
    match data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => {
            matches!(id, 332 | 344 | 368 | 384) || (id == 373 && s.damage() & 0x4000 != 0)
        }
        #[cfg(feature = "v1_12_2")]
        DataSet::V1_12 => matches!(id, 332 | 344 | 384 | 438 | 441),
        #[cfg(feature = "v1_16_5")]
        DataSet::V1_16_5 => ghast_data::v1_16_5::Item::from_id(id).is_some_and(|i| {
            matches!(
                i.info().name,
                "snowball" | "egg" | "experience_bottle" | "splash_potion" | "lingering_potion"
            )
        }),
        #[allow(unreachable_patterns)]
        _ => {
            let _ = id;
            false
        }
    }
}

/// A bow whose release damages it on the client (1.8 `ItemStack.damage`).
fn bow_damaged_on_client(data: crate::version::DataSet, item: u16) -> bool {
    #[cfg(feature = "v1_8")]
    use crate::version::DataSet;
    match data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => item == 261,
        #[allow(unreachable_patterns)]
        _ => {
            let _ = item;
            false
        }
    }
}

/// The container a finished drink or stew leaves (raw item id), per version.
fn finish_container(data: crate::version::DataSet, item: u16) -> Option<i32> {
    #[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    use crate::version::DataSet;
    match data {
        #[cfg(feature = "v1_8")]
        DataSet::V1_8 => match item {
            373 => Some(374),
            335 => Some(325),
            282 => Some(281),
            _ => None,
        },
        #[cfg(feature = "v1_12_2")]
        DataSet::V1_12 => match item {
            373 => Some(374),
            335 => Some(325),
            282 | 413 | 436 => Some(281),
            _ => None,
        },
        #[cfg(feature = "v1_16_5")]
        DataSet::V1_16_5 => {
            use ghast_data::v1_16_5::Item;
            let to = match Item::from_id(item)?.info().name {
                "potion" | "honey_bottle" => "glass_bottle",
                "milk_bucket" => "bucket",
                "mushroom_stew" | "rabbit_stew" | "beetroot_soup" | "suspicious_stew" => "bowl",
                _ => return None,
            };
            Item::from_name(to).map(|i| i32::from(i.id()))
        }
        #[allow(unreachable_patterns)]
        _ => {
            let _ = item;
            None
        }
    }
}

/// 1.12 `PlayerEntity.tick`: when the held stack is not the last tick's item (1.12
/// `ItemStack.equals`: the same item, and for an item without durability the same damage
/// value), the attack cooldown resets after this tick's count (the next key handling reads
/// 0). Only a change of the raw (item, damage) pair is looked at further.
#[inline]
fn cooldown_held_check(c: &mut Core) {
    let now = c.inv.held().map_or((-1, 0), |s| (s.id(), s.damage()));
    if now != c.cooldown_held {
        cooldown_held_changed(c, now);
    }
}

#[cold]
#[inline(never)]
fn cooldown_held_changed(c: &mut Core, now: (i32, i16)) {
    let old = c.cooldown_held;
    c.cooldown_held = now;
    let same = old.0 == now.0
        && (c.opts.caps.cooldown_reset == crate::version::CooldownReset::Item
            || old.1 == now.1
            || c.inv
                .held()
                .is_some_and(|s| s.is_damageable(c.inv.version())));
    if !same {
        c.hands.cooldown_reset_pending = true;
    }
}

/// 1.9+ `ClientPlayerEntity.onTrackedDataSet(LIVING_FLAGS)`: the server says we use an item
/// (bit 1, bit 2 the off hand) while we do not: the stack in that hand is in use now; it says
/// we do not while we do: the use ends (no packet).
#[cold]
#[inline(never)]
fn living_flags_use(c: &mut Core, flags: u8) {
    let active = flags & 1 != 0;
    if active && !c.hands.using_item() {
        let off_hand = flags & 2 != 0;
        let stack = if off_hand {
            c.inv.offhand()
        } else {
            c.inv.held()
        };
        if let Some(id) = stack.and_then(|s| u16::try_from(s.id()).ok()) {
            c.hands.server_start_using(off_hand, id);
        }
    } else if !active && c.hands.using_item() {
        c.hands.stop_using();
    }
}

/// The food level the hands' eat test reads (`canConsume`): 1.8 / 1.12 eat nothing while
/// invulnerable (creative), 1.16.5 eats anything then.
#[inline]
fn use_food_level(c: &Core) -> i32 {
    use_food_level_of(&c.abilities, c.opts.caps.invulnerable_eating, c.health.food)
}

/// [`use_food_level`] from its parts.
#[inline]
fn use_food_level_of(
    abilities: &crate::common::Abilities,
    eating: crate::version::InvulnerableEating,
    food: i32,
) -> i32 {
    if abilities.invulnerable() {
        match eating {
            crate::version::InvulnerableEating::Never => return -1,
            crate::version::InvulnerableEating::Always => return 0,
            crate::version::InvulnerableEating::Hunger => {}
        }
    }
    food
}

/// 1.8 `PlayerEntity.tick`, 1.12 `updateActiveHand`, 1.16.5 `tickActiveItemStack`: the item
/// use goes on while the used hand holds the stack it started with (the same slot, no server
/// write of it since) or, on 1.16.5, the same item; else it ends without a packet.
#[inline(never)]
fn held_use_check(c: &mut Core) {
    let off_hand = c.hands.use_item().is_some_and(|(off, _)| off);
    let stack = if off_hand {
        c.inv.offhand()
    } else {
        c.inv.held()
    };
    let now = if c.opts.caps.use_stop == crate::version::UseStop::HeldItemChanged {
        let id = stack.map_or(0, |s| u16::try_from(s.id()).unwrap_or(u16::MAX));
        (c.hands.use_serial, 0, id)
    } else if off_hand {
        (c.hands.use_serial, 255, c.inv.offhand_writes())
    } else {
        (c.hands.use_serial, c.held_slot, c.inv.held_writes())
    };
    match c.use_mark {
        Some(m) if m.0 != now.0 => c.use_mark = Some(now),
        None => c.use_mark = Some(now),
        Some(m) if m != now => {
            c.hands.stop_using();
            c.use_mark = None;
        }
        Some(_) => {}
    }
}

/// Our movement speed attribute from the server (the sim replaces its modifiers with it).
fn movement_speed(
    c: &Core,
    sim: &mut (impl Sim + ?Sized),
    base: f64,
    modifiers: &[(uuid::Uuid, f64, i8)],
) {
    log::debug!(
        "[{}] t{} movement speed base {base:?} modifiers {modifiers:?}",
        c.opts.name,
        c.tick
    );
    let mods: Vec<(u128, f64, u8)> = modifiers
        .iter()
        .map(|&(id, amount, op)| (id.as_u128(), amount, op as u8))
        .collect();
    sim.movement_speed(base, &mods);
}

/// A 1.20.5+ attribute's value (`AttributeInstance.calculateValue`: additions, then
/// multiplied-base, then multiplied-total modifiers; clamped to the attack speed range).
fn modern_attribute_value(a: &crate::common::AttributeUpdate) -> f64 {
    let ops = |op: i8| a.modifiers.iter().filter(move |m| m.2 == op).map(|m| m.1);
    let d = a.base + ops(0).sum::<f64>();
    let mut e = d;
    for v in ops(1) {
        e += d * v;
    }
    for v in ops(2) {
        e *= 1.0 + v;
    }
    e.clamp(0.0, 1024.0)
}

/// Knockback enchantment level of a stack (see [`enchant_level`]).
fn knockback(s: &ghast_inventory::Stack) -> u8 {
    enchant_level(s, 19, "minecraft:knockback")
}

/// Efficiency level of a stack (see [`enchant_level`]).
fn efficiency(s: &ghast_inventory::Stack) -> u8 {
    enchant_level(s, 32, "minecraft:efficiency")
}

/// An enchantment level from the stack NBT: the 1.8 `ench` list with numeric ids, or the 1.13+
/// `Enchantments` list with names. Parsed only when the stack has NBT.
fn enchant_level(s: &ghast_inventory::Stack, id_1_8: i32, name: &str) -> u8 {
    use ghast_protocol::nbt::Tag;
    let Some(root) = s.nbt().and_then(|n| n.parse().ok().flatten()) else {
        return 0;
    };
    let Some(c) = root.tag.as_compound() else {
        return 0;
    };
    let num = |t: Option<&Tag>| match t {
        Some(Tag::Short(v)) => i32::from(*v),
        Some(Tag::Int(v)) => *v,
        Some(Tag::Byte(v)) => i32::from(*v),
        _ => -1,
    };
    for key in ["ench", "Enchantments"] {
        if let Some(Tag::List(l)) = c.get(key) {
            for e in l.items.iter().filter_map(Tag::as_compound) {
                let hit = match e.get("id") {
                    Some(Tag::String(n)) => n == name,
                    other => num(other) == id_1_8,
                };
                if hit {
                    return u8::try_from(num(e.get("lvl")).clamp(0, 255)).unwrap_or(0);
                }
            }
        }
    }
    0
}

impl<S: Sim> Engine<S> {
    pub(crate) fn new(opts: CoreOptions, mut sim: S) -> Self {
        sim.set_entity_push(opts.entity_push);
        Engine {
            core: Core::new(opts),
            sim,
            state: BehaviorState::default(),
        }
    }

    /// A chat session was started in the wire layer: announce it on the next tick, from the
    /// connection tick like vanilla (`ClientPacketListener.tick` → `setKeyPair`).
    pub(crate) fn request_chat_session(&mut self) {
        self.core.chat_session_due = true;
    }

    /// A join game arrived and no reconfiguration dropped the level since.
    pub(crate) fn joined(&self) -> bool {
        self.core.joined
    }

    /// Bytes arrived from the server (liveness for the silent-server guard).
    pub(crate) fn note_inbound(&mut self, now: Instant) {
        self.core.last_inbound = Some(now);
    }

    /// Time of the last inbound bytes.
    pub(crate) fn last_inbound(&self) -> Option<Instant> {
        self.core.last_inbound
    }

    /// Keeps the scoreboard teams from now on ([`Interests::TEAMS`]; off frees them).
    pub(crate) fn track_teams(&mut self, on: bool) {
        if on != self.core.teams.is_some() {
            self.core.teams = on.then(Box::default);
        }
    }

    /// Keeps the HUD from now on ([`Interests::HUD`]; off frees it); `chat`: the behaviour
    /// wants chat messages ([`Interests::CHAT`]).
    pub(crate) fn track_hud(&mut self, on: bool, chat: bool) {
        if on != self.core.hud.is_some() {
            self.core.hud = on.then(Box::default);
        }
        self.core.chat_events = chat;
    }

    /// The wire layer's prediction sequence after writing packets.
    pub(crate) fn note_sequence(&mut self, sequence: Option<i32>) {
        self.core.sequence = sequence;
    }

    /// After a world packet: a prediction answer that moved the player back
    /// ([`Sim::take_snap`]) moves the engine's pose with it.
    #[inline]
    pub(crate) fn sync_snap(&mut self) {
        if let Some(p) = self.sim.take_snap() {
            log::debug!(
                "[{}] t{} moved back to {:.3} {:.3} {:.3}: a restored block holds the player",
                self.core.opts.name,
                self.core.tick,
                p.x,
                p.y,
                p.z
            );
            self.core.pose.pos = p;
        }
    }

    /// The bot's name (for logs).
    pub(crate) fn name(&self) -> &str {
        &self.core.opts.name
    }

    /// Queues a raw packet copy for the behaviour's next tick.
    pub(crate) fn push_raw(&mut self, p: RawInbound) {
        let ev = &mut self.core.pending;
        if ev.raw.len() < MAX_PENDING_RAW {
            ev.raw.push(p);
        } else {
            ev.raw_dropped += 1;
        }
    }

    /// The raw packet ids the behaviour wants (none once it failed or finished).
    pub(crate) fn raw_packets<B: Behavior>(&self, b: &B) -> std::borrow::Cow<'static, [i32]> {
        if self.state.failed || self.state.done {
            std::borrow::Cow::Borrowed(&[])
        } else {
            b.raw_packets(self.core.opts.caps.version)
        }
    }

    /// The inventory (the connection feeds it its packets).
    pub(crate) fn inventory_mut(&mut self) -> &mut ghast_inventory::Inventory {
        &mut self.core.inv
    }

    /// An inventory packet was applied: the sim takes the hands now when it reads them at
    /// packet time (`Sim::hands_at_packet`).
    pub(crate) fn hands_changed(&mut self) {
        self.sim.hands_at_packet(&self.core.inv);
    }

    /// 1.8 – 1.16.5: the inventory has just opened the mount screen of entity `entity_id`; its
    /// slot rules are read off the tracked entity when the sim can (a behaviour's
    /// `TickContext::set_mount_rules` later still wins).
    pub(crate) fn mount_screen_opened(&mut self, entity_id: i32) {
        if let Some(r) = self.sim.mount_rules(entity_id) {
            self.core.inv.set_mount_rules(Some(r));
        }
    }

    /// Outbound packets produced since the last call, in send order.
    pub(crate) fn outbound(&mut self) -> &mut Vec<Outbound> {
        &mut self.core.out
    }

    /// Set when the behaviour asked to disconnect.
    pub(crate) fn quit_requested(&self) -> Option<&str> {
        self.core.quit.as_deref()
    }

    pub(crate) fn core_name(&self) -> &str {
        &self.core.opts.name
    }

    /// [`crate::Client::accept_required_resource_packs`].
    pub(crate) fn accept_required_packs(&self) -> bool {
        self.core.opts.accept_required_packs
    }

    pub(crate) fn tick_count(&self) -> u64 {
        self.core.tick
    }

    /// Applies one inbound packet (except disconnect and compression, which the connection
    /// handles).
    pub(crate) fn handle(&mut self, p: Inbound) {
        let c = &mut self.core;
        let sim = &mut self.sim;
        match p {
            Inbound::KeepAlive(id) => c.out.push(Outbound::KeepAlive(id)),
            Inbound::JoinGame(j) => {
                c.entity_id = j.entity_id;
                // LocalPlayer's main arm comes from the client option.
                sim.set_main_arm_left(c.opts.settings.main_hand == 0);
                c.game_mode = j.game_mode;
                c.respawn_screen = j.respawn_screen;
                // A join always creates a new client world (the world itself was cleared by
                // the world packet routing).
                c.dimension = j.dimension;
                c.joined = true;
                // A new client level has an empty scoreboard.
                if let Some(t) = &mut c.teams {
                    **t = crate::teams::Teams::default();
                }
                c.pending.joined = true;
                // The level's loading screen replaces any dialog.
                c.dialog = None;
                c.health = Health::default();
                c.abilities = Abilities::default();
                c.reset_player("join game");
                sim.reset_player();
                sim.spectator(c.game_mode == GameMode::Spectator);
                // ClientPlayNetworkHandler.onGameJoin: settings, then the brand (1.20.2+ sends
                // both in the configuration state instead).
                if !c.opts.caps.configuration_state {
                    c.out.push(Outbound::Settings(c.opts.settings.clone()));
                    if let Some(brand) = &c.opts.brand {
                        c.out.push(Outbound::Brand(brand.clone()));
                    }
                }
                log::info!(
                    "[{}] joined: entity {} {:?} dimension {}",
                    c.opts.name,
                    c.entity_id,
                    c.game_mode,
                    c.dimension
                );
            }
            Inbound::Respawn {
                dimension,
                game_mode,
                keep,
            } => {
                if dimension != c.dimension {
                    c.dimension = dimension;
                }
                c.game_mode = game_mode;
                c.pending.respawned = true;
                c.reset_player("respawn");
                sim.respawn_player(keep);
                sim.spectator(c.game_mode == GameMode::Spectator);
            }
            Inbound::Teleport(t) => {
                if c.teleported_once {
                    log::debug!(
                        "[{}] t{} teleport {:?} {:?} {:?} yaw {:?} pitch {:?} flags {}; we had sent \
                         {:?} {:?} {:?} yaw {:?} pitch {:?} ground {}",
                        c.opts.name,
                        c.tick,
                        t.x,
                        t.y,
                        t.z,
                        t.yaw,
                        t.pitch,
                        t.flags,
                        c.sent.pos.x,
                        c.sent.pos.y,
                        c.sent.pos.z,
                        c.sent.yaw,
                        c.sent.pitch,
                        c.sent.on_ground
                    );
                }
                let (sent_before, pose_before) = (c.sent, c.pose);
                sim.teleport(&mut c.pose, &t);
                sim.teleport_sequence(c.sequence);
                if c.pending.teleports.len() < MAX_PENDING_TELEPORTS {
                    c.pending.teleports.push(TeleportEvent {
                        teleport: t,
                        sent_before,
                        pose_before,
                        after: c.pose,
                    });
                }
                if c.opts.caps.teleport_confirm_pose {
                    // 26.3 handleMovePlayer: one accept_teleportation with the pose the player
                    // took (the server runs it through its movement checks), and
                    // `gameMode.stopDestroyBlock()`.
                    c.out.push(Outbound::TeleportConfirmPose {
                        id: t.teleport_id.unwrap_or(0),
                        pos: c.pose.pos,
                        yaw: c.pose.yaw,
                        pitch: c.pose.pitch,
                    });
                    c.hands.stop_destroy_block(&mut c.out);
                } else {
                    if let Some(id) = t.teleport_id {
                        c.out.push(Outbound::TeleportConfirm(id));
                    }
                    c.out.push(Outbound::Move(MovePacket::PositionLook {
                        horizontal_collision: false,
                        pos: c.pose.pos,
                        yaw: c.pose.yaw,
                        pitch: c.pose.pitch,
                        on_ground: false,
                    }));
                }
                // The server now has this pose; vanilla's lastReported* are not touched.
                c.sent = Pose {
                    on_ground: false,
                    ..c.pose
                };
                if !c.teleported_once {
                    log::debug!(
                        "[{}] t{} spawn position {:.3} {:.3} {:.3}",
                        c.opts.name,
                        c.tick,
                        c.pose.pos.x,
                        c.pose.pos.y,
                        c.pose.pos.z
                    );
                }
                c.teleported_once = true;
                c.pending.teleported = true;
            }
            Inbound::Chat(m) => {
                // the HUD's share is out of line (rare: only with `Interests::HUD`)
                let m = if c.hud.is_some() {
                    match hud_chat(c, m) {
                        Some(m) => m,
                        // decoded for the HUD only
                        None => return,
                    }
                } else {
                    m
                };
                if c.pending.chat.len() < MAX_PENDING_CHAT {
                    c.pending.chat.push(m);
                } else {
                    c.pending.chat_dropped += 1;
                }
            }
            p @ (Inbound::BossBar(_)
            | Inbound::Title(_)
            | Inbound::ActionBar(_)
            | Inbound::TabList { .. }
            | Inbound::TabComplete(_)) => hud_packet(c, p),
            Inbound::Time(t) => {
                c.clocks.apply(&t);
                // the dimension's day clock (26.x: by its world clock registry id)
                c.day_clock = sim.day_clock();
            }
            Inbound::Health(h) => {
                let was_dead = c.dead;
                // The absorption comes from our entity data, not from update_health.
                c.health = Health {
                    absorption: c.health.absorption,
                    ..h
                };
                sim.food(h.food);
                // isAlive(): a dead player does not wait for its section (26.1 load gate).
                sim.player_alive(h.health > 0.0);
                c.pending.health_changed = true;
                if h.health <= 0.0 && !was_dead {
                    c.dead = true;
                    c.pending.died = true;
                    log::info!("[{}] t{} died", c.opts.name, c.tick);
                }
            }
            Inbound::Died { entity_id } => {
                if entity_id == c.entity_id && !c.respawn_screen {
                    // 1.16 immediate respawn: the client respawns without a death screen.
                    c.out.push(Outbound::Respawn);
                }
            }
            Inbound::Death(d) => {
                if d.entity_id == c.entity_id && !c.respawn_screen {
                    // 1.16 immediate respawn: the client respawns without a death screen.
                    c.out.push(Outbound::Respawn);
                }
                c.pending.more().deaths.push(d);
            }
            Inbound::SpawnPoint(p) => c.spawn_point = Some(p),
            Inbound::Teams(p) => {
                if let Some(t) = &mut c.teams
                    && !t.apply(&p)
                {
                    log::debug!("[{}] t{} team packet not applied", c.opts.name, c.tick);
                }
            }
            Inbound::Damage(h) => {
                if h.entity_id == c.entity_id {
                    c.last_hurt = Some(c.tick + 1);
                    c.pending.more().hurt.push(h);
                }
            }
            Inbound::EffectApplied(e) => {
                if e.entity_id == c.entity_id {
                    c.effects.insert(e.id, e.amplifier);
                    sim.status_effects(&c.effects);
                    let a = crate::common::ActiveEffect {
                        id: e.id,
                        amplifier: e.amplifier,
                        duration: e.duration,
                        flags: e.flags,
                        received_tick: c.tick + 1,
                    };
                    match c.active_effects.iter_mut().find(|x| x.id == e.id) {
                        Some(x) => *x = a,
                        None => c.active_effects.push(a),
                    }
                    c.pending
                        .more()
                        .effects
                        .push(crate::common::EffectEvent::Applied(a));
                }
            }
            Inbound::Abilities(a) => {
                c.abilities = a;
                c.pose.flying = a.flying();
                sim.abilities(a);
            }
            Inbound::HeldSlot(s) => {
                if (0..9).contains(&s) {
                    // Only the inventory's selection changes; the controller's copy does not,
                    // so the next sync echoes it (as vanilla does).
                    if c.held_slot != s as u8
                        && c.opts.caps.use_stop == crate::version::UseStop::AtSelect
                    {
                        c.hands.stop_using();
                    }
                    c.held_slot = s as u8;
                    c.slot_from_server = true;
                }
            }
            Inbound::GameState { reason, value } => match reason {
                // Weather (the 26.1 riptide reads the rain).
                1 | 2 | 7 => sim.weather(reason, value),
                3 => {
                    c.game_mode = GameMode::from_wire(value as u8);
                    sim.spectator(c.game_mode == GameMode::Spectator);
                    // 26.x ServerPlayer.setGameMode(SPECTATOR) calls stopUsingItem and the living
                    // flags clear the client's use: stopping at once stands in for that. 1.8.9 –
                    // 1.16.5 stop nothing (the use runs until release or finish).
                    if c.game_mode == GameMode::Spectator && c.opts.caps.spectator_switch_stops_use
                    {
                        c.hands.stop_using();
                    }
                    c.pending.game_mode_changed = true;
                }
                // 1.15+: "immediate respawn" gamerule (1 = no respawn screen).
                11 if c.opts.caps.immediate_respawn_rule => c.respawn_screen = value == 0.0,
                // 1.21.4+ LEVEL_CHUNKS_LOAD_START: the level's chunks are on their way.
                13 if c.opts.caps.player_loaded_gate => {
                    c.level_load_started = true;
                    sim.level_load_start();
                }
                _ => {}
            },
            // Window confirms are answered by the inventory (exactly once).
            Inbound::Transaction { .. } => {}
            Inbound::OpenWindow(id) => c.open_window = id,
            Inbound::CloseWindow(_) => c.open_window = 0,
            Inbound::Velocity { entity_id, motion } => {
                if entity_id == c.entity_id {
                    sim.velocity(motion, false);
                }
            }
            Inbound::ExplosionPush(motion) => sim.velocity(motion, true),
            Inbound::MovementSpeed {
                entity_id,
                base,
                modifiers,
            } => {
                if entity_id == c.entity_id {
                    movement_speed(c, sim, base, &modifiers);
                }
            }
            Inbound::LegacyAttributes {
                entity_id,
                movement_speed: speed,
                attack_speed,
            } => {
                if entity_id == c.entity_id {
                    if let Some((base, modifiers)) = speed {
                        movement_speed(c, sim, base, &modifiers);
                    }
                    if let Some((base, modifiers)) = attack_speed {
                        let mut m = ghast_physics::attribute::Modifiers::NONE;
                        for &(id, amount, op) in &modifiers {
                            m.insert(id.as_u128(), amount, op as u8);
                        }
                        c.attack_speed = m.value(base);
                    }
                }
            }
            Inbound::Effect {
                entity_id,
                id,
                amplifier,
            } => {
                if entity_id == c.entity_id {
                    c.effects.insert(id, amplifier);
                    sim.status_effects(&c.effects);
                }
            }
            Inbound::EffectRemoved { entity_id, id } => {
                if entity_id == c.entity_id {
                    c.effects.remove(&id);
                    sim.status_effects(&c.effects);
                    c.active_effects.retain(|x| x.id != id);
                    c.pending
                        .more()
                        .effects
                        .push(crate::common::EffectEvent::Removed(id));
                }
            }
            Inbound::EntityStatus { entity_id, status } => {
                if entity_id != c.entity_id {
                    sim.entity_event(entity_id, status);
                }
                // 9: the server finished our item use (eating, drinking).
                if entity_id == c.entity_id && status == 9 {
                    finish_food(c);
                    finish_consumes(c);
                    c.hands.finish_using();
                }
                // LivingEntity.handleStatus: 2 hurt, 33 thorns, 36 drowning, 37 burning (1.9+),
                // 44 sweet berry bush (1.14+); 26.x sends damage events instead.
                if entity_id == c.entity_id && matches!(status, 2 | 33 | 36 | 37 | 44) {
                    c.last_hurt = Some(c.tick + 1);
                    c.pending
                        .more()
                        .hurt
                        .push(crate::common::Hurt::from_status(entity_id, status));
                }
            }
            Inbound::Attributes {
                entity_id,
                attributes,
            } => {
                if entity_id == c.entity_id {
                    if let Some(a) = attributes.iter().find(|a| a.name == "attack_speed") {
                        c.attack_speed = modern_attribute_value(a);
                    }
                    sim.attributes(&attributes);
                } else {
                    sim.entity_attributes(entity_id, &attributes);
                }
            }
            Inbound::Ping(id) => c.out.push(Outbound::Pong(id)),
            Inbound::ChunkBatchStart => sim.chunk_batch_start(c.now_nanos()),
            Inbound::ChunkBatchFinished(size) => {
                let per_tick = sim.chunk_batch_finished(size, c.now_nanos());
                c.out.push(Outbound::ChunkBatchReceived(per_tick));
            }
            Inbound::StartConfiguration => {
                // Vanilla drops the level and the player until the next join.
                c.joined = false;
                // clearClientLevel → Hud.onDisconnected.
                if let Some(h) = &mut c.hud {
                    let ev = &mut c.pending;
                    h.reset(|e| push_hud(ev, e));
                }
                c.dialog = None;
                c.reset_player("reconfiguration");
                sim.drop_level();
            }
            Inbound::ResourcePackPush { id, required } => {
                // A client that never shows the prompt: optional packs are declined; required
                // ones are accepted (and reported loaded) when allowed, as the server would
                // otherwise disconnect.
                if required && c.opts.accept_required_packs {
                    for result in [3, 4, 0] {
                        c.out.push(Outbound::ResourcePackStatus { id, result });
                    }
                } else {
                    c.out.push(Outbound::ResourcePackStatus { id, result: 1 });
                }
            }
            Inbound::CookieRequest(key) => {
                // The wire layer fills in a stored value.
                c.out.push(Outbound::CookieResponse { key, value: None });
            }
            Inbound::StoreCookie { .. } => {}
            // The session driver ends the session (or follows the transfer).
            Inbound::Transfer { .. } => {}
            Inbound::Rotate {
                yaw,
                pitch,
                relative_yaw,
                relative_pitch,
            } => {
                // ClientPacketListener.handleRotatePlayer: set (or add), answer with a look.
                let yaw = if relative_yaw { c.pose.yaw + yaw } else { yaw };
                let pitch = if relative_pitch {
                    c.pose.pitch + pitch
                } else {
                    pitch
                };
                c.pose.yaw = yaw;
                c.pose.pitch = pitch.clamp(-90.0, 90.0);
                c.rotation.reset(c.pose.yaw, c.pose.pitch);
                c.out.push(Outbound::LookAnswer {
                    yaw: c.pose.yaw,
                    pitch: c.pose.pitch,
                });
                c.sent.yaw = c.pose.yaw;
                c.sent.pitch = c.pose.pitch;
            }
            Inbound::ShowDialog(d) => {
                log::debug!("[{}] t{} dialog \"{}\"", c.opts.name, c.tick, d.title);
                c.dialog = Some(d.clone());
                if c.dialogs_pending.len() < MAX_PENDING_DIALOGS {
                    c.dialogs_pending.push(crate::dialog::DialogEvent::Shown(d));
                }
            }
            Inbound::ClearDialog => {
                if c.dialog.take().is_some() && c.dialogs_pending.len() < MAX_PENDING_DIALOGS {
                    c.dialogs_pending.push(crate::dialog::DialogEvent::Cleared);
                }
            }
            Inbound::Disconnect(_) | Inbound::SetCompression(_) => {}
        }
    }

    /// The interests of the behaviour (the packet filter follows them).
    pub(crate) fn interests<B: Behavior>(&self, b: &B) -> Interests {
        if self.state.failed {
            Interests::NONE
        } else {
            b.interests()
        }
    }

    /// Ends the behaviour (session over).
    pub(crate) fn stop<B: Behavior>(&mut self, b: &mut B, reason: &str) {
        if self.state.started && !self.state.failed {
            self.state.failed = true;
            let name = self.core.opts.name.clone();
            if catch_unwind(AssertUnwindSafe(|| b.stop(reason))).is_err() {
                log::error!("[{name}] behaviour {} panicked in stop", b.name());
            }
        }
    }

    /// One client tick at `now` (dialog commands never parse: no command tree).
    #[cfg(test)]
    #[allow(dead_code, reason = "the engine tests need every version feature")]
    pub(crate) fn tick<B: Behavior>(&mut self, b: &mut B, now: Instant) {
        self.tick_with(b, now, &|_| crate::dialog::CommandCheck::ParseErrors);
    }

    /// One client tick at `now`; `commands` checks a dialog's command like vanilla's
    /// `verifyCommand` (the wire layer's command tree).
    pub(crate) fn tick_with<B: Behavior>(
        &mut self,
        b: &mut B,
        now: Instant,
        commands: &dyn Fn(&str) -> crate::dialog::CommandCheck,
    ) {
        let c = &mut self.core;
        c.tick += 1;
        // `ClientLevel.tickTime`: the game time and the clocks move on between updates.
        c.clocks.tick();
        // `Gui.tick` (every client tick, after the packets): the title and action bar count
        // down.
        if let Some(h) = &mut c.hud
            && h.counting()
        {
            hud_countdown(h, &mut c.pending);
        }
        // Per-tick packet-order guard and click timeout of the inventory.
        c.inv.tick();
        let was_ready = c.ready;
        // 1.21.4+ (`LocalPlayer.tick` without the old `hasChunkAt` check): once the level
        // loaded, the player ticks in an unloaded column too (its blocks read as void air).
        c.ready = c.teleported_once
            && ((c.opts.caps.player_loaded_gate && c.client_loaded) || c.column_loaded(&self.sim));
        if c.ready != was_ready {
            if c.ready {
                log::info!(
                    "[{}] t{} in the world at {:.3} {:.3} {:.3}",
                    c.opts.name,
                    c.tick,
                    c.pose.pos.x,
                    c.pose.pos.y,
                    c.pose.pos.z
                );
            } else {
                log::debug!(
                    "[{}] t{} player column not loaded: not ticking",
                    c.opts.name,
                    c.tick
                );
            }
        }
        if c.chat_session_due && c.joined {
            // ClientPacketListener.tick: the key pair future finished → chat_session_update,
            // before the level-load check.
            c.chat_session_due = false;
            c.out.push(Outbound::ChatSessionUpdate);
        }
        if c.opts.caps.player_loaded_gate && c.joined && !c.client_loaded {
            // 1.21.4+ LevelLoadTracker: after the server's "chunks load start" the level is
            // ready once the player's section is compiled and visible
            // (`isSectionCompiledAndVisible`; spectators and dead players at once); after 30 s
            // it lets the player in anyway. The first compile needs the 3x3 columns around the
            // player (`hasAllNeighbors`) and happens in a frame after the tick that received
            // them, so the earliest ready tick is the next one (a nearby section has no
            // fade-in). `player_loaded` goes out from the connection tick, before the key
            // handling and the player tick.
            c.load_wait += 1;
            let near = c.neighbourhood_loaded(&self.sim);
            c.near_loaded = if near {
                c.near_loaded.saturating_add(1)
            } else {
                0
            };
            // The oracle-proven gate (ghast_physics::modern::LoadGate) decides (dead players,
            // spectators and feet outside the build height included); "section compiled" is
            // ours: the nine columns on two consecutive ticks.
            let (compiled, timed_out) = (c.ready && c.near_loaded >= 2, c.load_wait >= 600);
            #[cfg(test)]
            let (compiled, timed_out) = c.test_gate.unwrap_or((compiled, timed_out));
            if self.sim.load_gate_tick(compiled, timed_out) {
                c.client_loaded = true;
                c.gate_tick = true;
                c.out.push(Outbound::PlayerLoaded);
                log::debug!("[{}] t{} player loaded", c.opts.name, c.tick);
            }
        }
        if !c.ready || (c.opts.caps.player_loaded_gate && !c.client_loaded) {
            // The client player does not tick outside a loaded column (1.16 vanilla; on 1.8
            // the bot waits for its column as well) nor before its level loaded (1.21.4+).
            if c.opts.caps.sends_tick_end && c.joined {
                c.out.push(Outbound::TickEnd);
            }
            // Behind the level-load gate only the player's entity tick counter runs.
            if c.opts.caps.player_loaded_gate && c.joined && !c.client_loaded {
                self.sim.tick_unloaded();
            }
            self.sim.tick_entities(&mut c.pose);
            c.stamp_entities(&mut self.sim);
            return;
        }

        let silent_for = c.last_inbound.map(|t| now.saturating_duration_since(t));
        let silent = silent_for.is_some_and(|d| d > c.opts.silent_hold);
        if silent != c.silent {
            c.silent = silent;
            if silent {
                log::warn!(
                    "[{}] t{} server silent for {} ms: behaviour on hold",
                    c.opts.name,
                    c.tick,
                    silent_for.unwrap_or_default().as_millis()
                );
            } else {
                log::info!(
                    "[{}] t{} server answering again: behaviour resumes",
                    c.opts.name,
                    c.tick
                );
            }
        }

        if silent {
            // Freeze: release the keys, keep only the vanilla movement packet.
            c.controls = Controls::default();
            c.aimed = false;
        } else if !self.state.failed && !self.state.done {
            std::mem::swap(&mut c.pending, &mut c.current);
            c.pending.clear();
            if let Some(a) = self.sim.take_absorption() {
                c.current.health_changed |= a.to_bits() != c.health.absorption.to_bits();
                c.health.absorption = a;
            }
            if let Some(f) = self.sim.take_living_flags()
                && c.opts.caps.living_flags_drive_use
            {
                living_flags_use(c, f);
            }
            if !c.dialogs.is_empty() || !c.dialogs_pending.is_empty() {
                c.dialogs.clear();
                std::mem::swap(&mut c.dialogs, &mut c.dialogs_pending);
            }
            c.current.inventory = c.inv.drain_events();
            if !c.hands.use_events.is_empty() {
                take_use_events(c);
            }
            if let Some(s) = self.sim.entities_mut() {
                let ev = s.drain_events();
                let n = ev.len();
                if n > 0 {
                    let skip = n.saturating_sub(MAX_PENDING_ENTITY_EVENTS);
                    let m = c.current.more();
                    m.entities.extend(ev.skip(skip));
                    m.entities_dropped = skip;
                }
            }
            c.current.block_updates_dropped =
                self.sim.drain_block_updates(&mut c.current.block_updates);
            if c.current.inventory.player_changed {
                // Armour enchantments that change movement / digging.
                let ench = |a: usize, id: i32, name: &str| {
                    c.inv.armor(a).map_or(0, |s| enchant_level(s, id, name))
                };
                let depth = ench(3, 8, "minecraft:depth_strider");
                let soul = ench(3, -1, "minecraft:soul_speed");
                c.aqua_affinity = ench(0, 6, "minecraft:aqua_affinity") > 0;
                self.sim.boots(depth, soul);
                self.sim.feet_item(c.inv.armor(3).map(|s| s.id()));
            }
            // what the open screen sent by itself while the server's packets were applied (the
            // 1.16.5 anvil's rename_item), before this tick's actions
            for o in c.inv.take_screen_packets() {
                c.out.push(Outbound::Inventory(o));
            }
            let started = self.state.started;
            self.state.started = true;
            if !started {
                c.rotation.reset(c.pose.yaw, c.pose.pitch);
            }
            let name = c.opts.name.clone();
            let result = catch_unwind(AssertUnwindSafe(|| {
                let held = held_item(&c.inv, &self.sim);
                let mut ctx = TickContext {
                    core: c,
                    world: &self.sim,
                    held,
                    crosshair: std::cell::OnceCell::new(),
                    commands,
                };
                if !started {
                    b.start(&mut ctx);
                }
                b.tick(&mut ctx);
                b.running()
            }));
            match result {
                Ok(true) => {}
                Ok(false) => {
                    self.state.done = true;
                    log::info!("[{name}] behaviour {} finished", b.name());
                }
                Err(_) => {
                    log::error!("[{name}] behaviour {} panicked: stopped", b.name());
                    self.stop(b, "panic");
                }
            }
        }

        let c = &mut self.core;
        // The turn: vanilla turns the player at frame time, before the tick's key handling, so
        // the buttons pick with this tick's look and the movement packet carries the same look.
        // Rotation runs only on ticks the behaviour aimed (budgets untouched otherwise).
        c.turned = false;
        #[cfg(test)]
        if let Some((yaw, pitch)) = c.forced_look.take() {
            c.turned = yaw != c.pose.yaw || pitch != c.pose.pitch;
            c.pose.yaw = yaw;
            c.pose.pitch = pitch;
            c.aimed = false;
        }
        // The behaviour may have switched entity pushes for this tick's entity ticks.
        if c.entity_push != c.entity_push_sim {
            c.entity_push_sim = c.entity_push;
            self.sim.set_entity_push(c.entity_push);
        }
        // ClientPlayerInteractionManager.tick (syncSelectedSlot) runs before the key
        // processing: a held slot the server changed is echoed before any click.
        if c.held_slot != c.sent_slot {
            c.sent_slot = c.held_slot;
            c.out.push(Outbound::HeldSlot(i16::from(c.sent_slot)));
        }
        c.slot_from_server = false;
        // MinecraftClient.tick key processing (a GUI takes the mouse: buttons up).
        {
            // The screen as the inventory models it (vanilla: a window the client has no
            // screen for opens none; a window the client closed is gone at once).
            let gui = c.inv.gui_open();
            // 26.1: the riptide strength of the held tridents, while it can matter.
            if self.sim.modern_inputs() && ((c.buttons.right && !gui) || c.hands.using_item()) {
                self.sim.held_use_inputs(&mut c.inv);
            }
            let eye = pick_eye_height(&self.sim, c.opts.caps, c.pose.sneaking);
            let eyes = Vec3::new(c.pose.pos.x, c.pose.pos.y + eye, c.pose.pos.z);
            let sim = &self.sim;
            let blocks = |x: i32, y: i32, z: i32| sim.block_query(x, y, z);
            let blocked = |p: ghast_protocol::BlockPos, f: crate::common::Face, id: u16| {
                sim.place_suppressed(p, f, id)
            };
            let pick_rot = pick_rotation(c);
            let look = hands::look_vector(pick_rot.0, pick_rot.1);
            let held_id = c.inv.held().and_then(|s| u16::try_from(s.id()).ok());
            // The death screen takes the input too, until the respawn.
            let (left, right) = (
                c.buttons.left && !gui && !c.dead,
                c.buttons.right && !gui && !c.dead,
            );
            // GameRenderer.updateTargetedEntity before the key handling: one oracle-proven
            // pick for the block and the entity. With both buttons up the hands never read it
            // (no click, and the dig is reset whatever the target), so it is only computed
            // when a button is down — here, at the vanilla pick point, from this state.
            let (target, entity) = if left || right {
                c.pick.fill(sim, c.opts.caps, eyes);
                let crosshair = sim.crosshair_target(&PickQuery {
                    eyes,
                    rotation: pick_rot,
                    look,
                    held: held_id,
                    now: true,
                    creative: c.game_mode == GameMode::Creative,
                    player_bb: pick_box(c.pose.pos),
                    entities: &c.pick.entities,
                });
                let (b, mut e) = c.pick.split(crosshair, eyes);
                if right
                    && let Some(h) = &mut e
                    && let Some(ents) = sim.entities()
                {
                    h.interact = entity_click(c, ents, h.id);
                }
                (b, e)
            } else {
                (None, None)
            };
            let in_water = blocks(
                eyes.x.floor() as i32,
                eyes.y.floor() as i32,
                eyes.z.floor() as i32,
            )
            .is_some_and(|b| b.water);
            let mut held = held_item(&c.inv, sim);
            let mut off_held = off_held_item(&c.inv, sim);
            let creative = c.game_mode == GameMode::Creative;
            if right {
                use_equips(c, creative, &mut held, &mut off_held);
            }
            let mut placed = false;
            let first = c.out.len();
            // right clicks: the version's oracle-proven rules (`Sim::place_rules`,
            // `Sim::air_use`), built only on a tick with the right button (no work on the plain
            // tick)
            let rules_now;
            let rules: &dyn hands::RightRules = if right {
                rules_now = click_rules(
                    sim,
                    &c.inv,
                    &c.pose,
                    c.game_mode,
                    &c.abilities,
                    eyes,
                    use_food_level_of(&c.abilities, c.opts.caps.invulnerable_eating, c.health.food),
                );
                &rules_now
            } else {
                &hands::NoRightRules
            };
            let mut io = HandsIo {
                blocks: &blocks,
                target,
                held,
                held_stack: c.inv.held().cloned(),
                inv_version: c.inv.version(),
                food: use_food_level(c),
                off_held,
                off_stack: c.inv.offhand().cloned(),
                entity,
                factors: DigFactors {
                    on_ground: c.pose.on_ground,
                    in_water,
                    aqua_affinity: c.aqua_affinity,
                    haste: c.effects.get(&3).map_or(0, |a| (*a as u8).wrapping_add(1)),
                    fatigue: c.effects.get(&4).map_or(0, |a| (*a as u8).wrapping_add(1)),
                },
                sneaking: c.pose.sneaking,
                out: &mut c.out,
                broken: &mut c.broken_now,
                placed: &mut placed,
                spectator: c.game_mode == GameMode::Spectator,
                caps: c.opts.caps,
                creative,
                creative_dig: creative && c.opts.caps.creative_instant_dig,
                place_blocked: &blocked,
                rules,
            };
            c.hands.tick(left, right, &mut io);
            // Other placements: the server's set_slot brings the new count of the held stack.
            let _ = placed;
            // interactItem: the item's use put the stack on (the server's slot updates follow).
            if right && let Some(off_hand) = c.hands.equipped.take() {
                equip_from_hand(&mut c.inv, off_hand, creative);
            }
            predict_planting(c, sim, first);
            // The client's own stack changes of this tick's clicks (a use, a release, an
            // entity click: each one wrote a packet, so idle ticks skip it all).
            if c.out.len() != first {
                click_stack_effects(c, first, entity);
                // this tick's item uses in the air that the version's rules decided (each wrote
                // its packet): their blocks and the hands' stacks on the client
                if !c.hands.air_used.is_empty() {
                    air_used(c, &mut self.sim);
                }
            }
        }
        // This tick's attacks (behaviour and button): `PlayerEntity.attack` runs on the client
        // right after each attack packet, before the player's movement.
        if !c.hands.attacks.is_empty() {
            attack_effects(c, &mut self.sim);
        }
        // PlayerEntity.tick before the movement: the use ends when the used stack left the
        // hand (1.8: another slot, or the server replaced the held stack).
        if c.hands.using_item() && c.opts.caps.use_stop != crate::version::UseStop::AtSelect {
            held_use_check(c);
        } else {
            c.use_mark = None;
        }
        // PlayerEntity.tick after the cooldown count: another held item resets it.
        if c.opts.caps.cooldown_reset != crate::version::CooldownReset::AtSelect {
            cooldown_held_check(c);
        }
        // The tick's dig packets (behaviour actions and buttons): broken blocks turn to air
        // and the version keeps its records of them for the server's answers.
        if c.hands.dug || !c.hands.placing.is_empty() {
            // Only 1.16.5 records the digs that broke nothing.
            if !c.broken_now.is_empty() || !c.hands.placing.is_empty() || self.sim.records_digs() {
                sent_predictions(c, &mut self.sim);
            }
            c.hands.dug = false;
            c.hands.placing.clear();
        }
        // ClientPlayerEntity.tickMovement: a flight toggle is told to the server before the move.
        if let Some(f) = c.want_flying.take() {
            let first = c.out.len();
            self.sim.set_flying(f, &mut c.out);
            if c.out.len() > first {
                c.pose.flying = f;
            } else if f && !c.pose.flying {
                log::debug!(
                    "[{}] t{} set_flying(true) refused: flight not allowed",
                    c.opts.name,
                    c.tick
                );
            }
        }
        // The gate tick keeps the look (the loading screen held the mouse); an aim set on it
        // turns from the next tick.
        let gate_tick = std::mem::take(&mut c.gate_tick);
        if c.aimed && !gate_tick {
            let (yaw, pitch) = c.rotation.step(c.pose.yaw, c.pose.pitch);
            if c.opts.hold_turn_on_action && !post_look_ok(c, &self.sim, yaw, pitch) {
                // Grim RotationPlace re-checks a dig / place with the look of the movement
                // packet that follows it: keep the mouse still on the clicked block this tick.
                c.held_turns += 1;
            } else {
                c.turned = yaw != c.pose.yaw || pitch != c.pose.pitch;
                c.pose.yaw = yaw;
                c.pose.pitch = pitch;
            }
            c.aimed = false;
        }
        let first = c.out.len();
        // 26.1 per-tick inputs: updatingUsingItem, the glider (the other versions' sims do
        // nothing here).
        // 26.1 per-tick inputs, only when something can need them: a use, a release, a jump
        // press, attached rockets.
        // The keys the movement reads: none while dead (`isMovementBlocked`, the death screen
        // releases them) or while a screen is open (`setScreen` releases them).
        let controls = movement_controls(c);
        if self.sim.modern_inputs()
            && (c.hands.using_item()
                || c.hands.released_use().is_some()
                || controls.jump
                || self.sim.pre_tick_wanted())
        {
            let pre = crate::sim::PreTick {
                using: c.hands.use_item(),
                released: c.hands.released_use(),
                controls,
                look: (c.pose.yaw, c.pose.pitch),
            };
            if !self.sim.pre_tick(&c.inv, &pre) {
                c.hands.stop_using();
            }
        }
        let using = c.hands.using_item();
        self.sim.hand_items(&mut c.inv);
        self.sim
            .step(&mut c.pose, controls, using, c.entity_id, &mut c.out);
        if c.opts.caps.pick_head_yaw {
            // PlayerEntity.tickNewAi: the head turns to the yaw.
            c.head_yaw = Some(c.pose.yaw);
        }
        // ClientLevel.tickEntities: after this tick's pick and key handling, and after the
        // player (the first entity in the client's tick list): the other entities' ticks see
        // the moved player and push it (1.12.2, 26.1+).
        self.sim.tick_entities(&mut c.pose);
        // 26.3 Minecraft.tick: LocalPlayer.sendChanges after the entities and block entities
        // (the movement packets of a tick among moving blocks wait for it).
        self.sim.send_changes(c.entity_id, &mut c.out);
        c.stamp_entities(&mut self.sim);
        c.hands.count_use_tick();
        for o in &c.out[first..] {
            let Outbound::Move(m) = o else { continue };
            match *m {
                MovePacket::Position { pos, .. } => c.sent.pos = pos,
                MovePacket::Look { yaw, pitch, .. } => {
                    c.sent.yaw = yaw;
                    c.sent.pitch = pitch;
                }
                MovePacket::PositionLook {
                    pos, yaw, pitch, ..
                } => {
                    c.sent.pos = pos;
                    c.sent.yaw = yaw;
                    c.sent.pitch = pitch;
                }
                MovePacket::Flying { .. } => {}
            }
            if matches!(
                m,
                MovePacket::Position { .. } | MovePacket::PositionLook { .. }
            ) {
                c.sent.motion = c.pose.motion;
            }
        }
        c.sent.on_ground = c.pose.on_ground;
        c.sent.sneaking = c.pose.sneaking;
        c.sent.sprinting = c.pose.sprinting;
        c.sent.flying = c.pose.flying;
        c.swings += count_swings(&c.out);
        // Minecraft.tick's screen check: a dead player without a screen gets the death screen
        // or, with the immediate-respawn rule (1.15+, `respawn_screen` off), asks to respawn,
        // every tick until the server's respawn arrives (also when it joined already dead,
        // which brings no death event). With the death screen the behaviour decides
        // (`TickContext::respawn`).
        if c.dead && c.joined && !c.respawn_screen && !c.inv.gui_open() {
            c.out.push(Outbound::Respawn);
        }
        // Minecraft.tick ends with `tick_end` (1.21.2+), after the player's packets.
        if c.opts.caps.sends_tick_end {
            c.out.push(Outbound::TickEnd);
        }

        if self.state.started && !self.state.failed {
            let name = c.opts.name.clone();
            let view = TickView {
                core: &self.core,
                world: &self.sim,
            };
            if catch_unwind(AssertUnwindSafe(|| b.after_tick(&view))).is_err() {
                log::error!(
                    "[{name}] behaviour {} panicked in after_tick: stopped",
                    b.name()
                );
                self.stop(b, "panic");
            }
        }
    }
}

/// Arm swings (main or off hand) in a packet list.
fn count_swings(out: &[Outbound]) -> u64 {
    out.iter()
        .filter(|o| matches!(o, Outbound::Swing | Outbound::SwingOffHand))
        .count() as u64
}

/// A read-only view after the movement step ([`Behavior::after_tick`]).
pub struct TickView<'a> {
    core: &'a Core,
    world: &'a dyn WorldView,
}

impl std::fmt::Debug for TickView<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TickView")
            .field("tick", &self.core.tick)
            .field("sent", &self.core.sent)
            .finish_non_exhaustive()
    }
}

impl TickView<'_> {
    /// Ticks since the session started.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.core.tick
    }

    /// The protocol version.
    #[must_use]
    pub fn version(&self) -> GameVersion {
        self.core.opts.caps.version
    }

    /// The client pose after this tick's movement step.
    #[must_use]
    pub fn pose(&self) -> &Pose {
        &self.core.pose
    }

    /// What the server has after this tick's movement packet (position, look, flags).
    #[must_use]
    pub fn sent(&self) -> &Pose {
        &self.core.sent
    }

    /// This tick's movement step hit a wall (see [`TickContext::horizontal_collision`]).
    #[must_use]
    pub fn horizontal_collision(&self) -> bool {
        self.world.collisions().0
    }

    /// This tick's movement step was cut vertically (see
    /// [`TickContext::vertical_collision`]).
    #[must_use]
    pub fn vertical_collision(&self) -> bool {
        self.world.collisions().1
    }

    /// Moving pistons ran into a case the physics model does not cover in the last tick (its
    /// packets and its movement step): 1.8 moving stairs, slabs, fences, walls, panes,
    /// trapdoors or iron bars next to the player (their moving box comes from bounds the model
    /// does not track); 1.8 a moving head's push whose outcome depends on the head plate a
    /// crosshair ray may have left on ticks the engine did not trace it (it traces the ray while
    /// blocks move or piston heads are within reach); 1.8 moving heads, slabs, stairs, fences,
    /// panes and trapdoors whose box comes from shared bounds another entity's client-side move
    /// or ray may have changed (items, orbs, projectiles, falling blocks, TNT, boats the player
    /// has boarded: without entity tracking, or with a tracker started after the join, the
    /// engine cannot rule them out, so it always assumes one); 1.8
    /// a push that meets a boat, a minecart,
    /// TNT, an end crystal, a fireball, a falling block, a rider or a ridden entity (with entity
    /// tracking the engine moves its copies of players, mobs and armor stands, which the
    /// crosshair then picks where vanilla draws them); 1.12.2 a piston touching an entity that
    /// rides or carries another or one of those solid objects; 1.16.5 one touching the boat the
    /// player just left; 1.16.5 a client shape update of a kind the model does not cover
    /// (redstone wire, vines, fire, bamboo, bells, note blocks, tripwire, kelp and nether vine
    /// stems, bubble columns next to a piston's writes); 26.1 / 26.2 a client shape update of a
    /// kind the model does not cover (doors, beds, chests, redstone wire, vines, fire, note
    /// blocks, ... next to a piston's writes), a piston next to a rider or a ridden entity or
    /// the boat the player left, moving blocks while the player rides. The
    /// simulation goes on with the model's result, so the pose may differ from vanilla's until
    /// the server corrects it. `false` while nothing moves. Not flagged: on 1.8 the player's own
    /// collision with a moving head whose box comes from a head plate a ray left on a tick the
    /// engine did not trace.
    #[must_use]
    pub fn piston_uncertain(&self) -> bool {
        self.world.piston_uncertain()
    }

    /// The world.
    #[must_use]
    pub fn world(&self) -> &dyn WorldView {
        self.world
    }

    /// The tracked entities (with [`Interests::ENTITIES`]).
    #[must_use]
    pub fn entities(&self) -> Option<&ghast_entity::Entities> {
        self.world.entities()
    }

    /// The inventory and the open window.
    #[must_use]
    pub fn inventory(&self) -> &ghast_inventory::Inventory {
        &self.core.inv
    }

    /// What the behaviour saw this tick (the events of [`TickContext::events`]).
    #[must_use]
    pub fn events(&self) -> &TickEvents {
        &self.core.current
    }

    /// Our entity id.
    #[must_use]
    pub fn entity_id(&self) -> i32 {
        self.core.entity_id
    }

    /// Health, food, saturation and absorption.
    #[must_use]
    pub fn health(&self) -> Health {
        self.core.health
    }

    /// Our active status effects (from `entity_effect` / `remove_entity_effect`, without
    /// entity tracking), with their durations and the tick each arrived; a new player entity
    /// (join, respawn) has none. [`crate::common::ActiveEffect::remaining`] counts down like
    /// the vanilla client. Changes: [`TickEvents::effects`].
    #[must_use]
    pub fn effects(&self) -> &[crate::common::ActiveEffect] {
        &self.core.active_effects
    }

    /// The world's spawn point from the server's last `spawn_position` (`None` before one).
    #[must_use]
    pub fn spawn_position(&self) -> Option<&crate::common::SpawnPoint> {
        self.core.spawn_point.as_ref()
    }

    /// The scoreboard teams (only with [`Interests::TEAMS`]; `None` without it).
    #[must_use]
    pub fn teams(&self) -> Option<&crate::teams::Teams> {
        self.core.teams.as_deref()
    }

    /// What the HUD shows now: boss bars, title, subtitle, action bar, the tab list's header
    /// and footer (only with [`Interests::HUD`]; `None` without it). See [`crate::hud`].
    #[must_use]
    pub fn hud(&self) -> Option<&crate::hud::Hud> {
        self.core.hud.as_deref()
    }

    /// The tick (as [`TickContext::tick`]) in which the behaviour first saw our last hurt
    /// ([`TickEvents::hurt`]); `None` before one and for a new player entity.
    #[must_use]
    pub fn last_hurt_tick(&self) -> Option<u64> {
        self.core.last_hurt
    }

    /// The world's time: game time and the dimension's time of day (`update_time`, counted on
    /// between the server's updates); `None` before the first update.
    #[must_use]
    pub fn world_time(&self) -> Option<crate::common::WorldTime> {
        self.core.clocks.world_time(self.core.day_clock)
    }

    /// Game mode.
    #[must_use]
    pub fn game_mode(&self) -> GameMode {
        self.core.game_mode
    }

    /// The selected hotbar slot.
    #[must_use]
    pub fn held_slot(&self) -> u8 {
        self.core.held_slot
    }

    /// The block being broken and its progress 0 … 1.
    #[must_use]
    pub fn mining(&self) -> Option<(ghast_protocol::BlockPos, f32)> {
        self.core.hands.mining()
    }

    /// Arm swings sent so far (see [`TickContext::swings`]).
    #[must_use]
    pub fn swings(&self) -> u64 {
        self.core.swings
    }

    /// Blocks broken so far.
    #[must_use]
    pub fn broken(&self) -> u64 {
        self.core.hands.broken
    }

    /// The current dimension (`"0"` / `"-1"` / `"1"` on 1.8, the world name on 1.16), as
    /// [`TickContext::dimension`].
    #[must_use]
    pub fn dimension(&self) -> &str {
        &self.core.dimension
    }

    /// Using the held item (eating, blocking, drawing a bow): movement input is slowed. As
    /// [`TickContext::using_item`].
    #[must_use]
    pub fn using_item(&self) -> bool {
        self.core.hands.using_item()
    }

    /// The serverbound packets of this tick in write order (its actions, the movement
    /// packet, `tick_end`), plus the answers to packets that arrived just before it; written
    /// to the socket right after [`Behavior::after_tick`]. A dig shows as
    /// [`Outbound::Dig`](crate::common::Outbound::Dig) with its status, block and face. The
    /// wire layer adds per-protocol details when it writes them (sequence numbers:
    /// [`TickView::prediction_sequence`]).
    #[must_use]
    pub fn outbound(&self) -> &[Outbound] {
        &self.core.out
    }

    /// [`TickContext::prediction_sequence`] (before this tick's packets are written).
    #[must_use]
    pub fn prediction_sequence(&self) -> Option<i32> {
        self.core.sequence
    }
}

#[cfg(all(test, feature = "v1_8"))]
impl Core {
    /// Test hook: the held slot as both the client and the server have it (no sync packet).
    pub(crate) fn test_set_slot(&mut self, slot: u8) {
        self.held_slot = slot;
        self.sent_slot = slot;
        self.inv.select(slot);
    }

    /// Test hook: the pose and the sent pose.
    pub(crate) fn test_poses(&mut self) -> (&mut Pose, &mut Pose) {
        (&mut self.pose, &mut self.sent)
    }

    /// Test hook: turns held back by the post-look check.
    pub(crate) fn test_held_turns(&self) -> u64 {
        self.held_turns
    }
}

#[cfg(all(test, feature = "v1_8"))]
impl TickContext<'_> {
    /// Test hook: this tick's look without a rotation step.
    pub(crate) fn test_force_look(&mut self, yaw: f32, pitch: f32) {
        self.core.forced_look = Some((yaw, pitch));
    }

    /// Test hook: the rotation controller (to predict a step).
    pub(crate) fn test_rotation(&self) -> Rotation {
        self.core.rotation
    }
}

/// Hands the tick's dig and block-item placement packets to the sim in packet order
/// ([`Sim::dig_sent`], [`Sim::place_sent`]): whether each dig broke its block on the client,
/// each packet's 1.19+ prediction sequence (counted from the wire's last sequence the way the
/// wire will number this tick's predicting packets: dig start / finish, place, use item) and
/// the player's position before the tick's movement.
#[cold]
#[inline(never)]
fn sent_predictions<S: Sim>(c: &mut Core, sim: &mut S) {
    use crate::common::DigStatus;
    let player = c.pose.pos;
    let mut sequence = c.sequence.unwrap_or(0);
    let mut broken = 0;
    let mut placing = c.hands.placing.iter().copied().peekable();
    let any_item = c.inv.held().is_some() || c.inv.offhand().is_some();
    // items used by predicted placements: main hand, off hand
    let mut used = [0u8; 2];
    for (i, o) in c.out.iter().enumerate() {
        match *o {
            Outbound::Dig { status, pos, .. } => {
                let predicting = matches!(status, DigStatus::Start | DigStatus::Finish);
                if predicting {
                    sequence = sequence.wrapping_add(1);
                } else if status != DigStatus::Abort {
                    continue;
                }
                let b = predicting && c.broken_now.get(broken) == Some(&pos);
                if b {
                    broken += 1;
                }
                sim.dig_sent(pos, status, b, sequence, player);
            }
            Outbound::Place {
                pos,
                face,
                cursor,
                ref held,
                off_hand,
            }
            | Outbound::PlaceInside {
                pos,
                face,
                cursor,
                ref held,
                off_hand,
            } => {
                sequence = sequence.wrapping_add(1);
                while placing.next_if(|&p| (p as usize) < i).is_some() {}
                if placing.next_if_eq(&(i as u32)).is_some()
                    && sim.place_sent(&crate::sim::predict::PlaceSent {
                        pos,
                        face,
                        held: held.as_ref(),
                        sneaking: c.pose.sneaking,
                        any_item,
                        game_mode: c.game_mode,
                        sequence,
                        player,
                        cursor: [cursor.x as f32, cursor.y as f32, cursor.z as f32],
                        yaw: c.pose.yaw,
                    })
                    && crate::sim::predict::placing_uses_item(c.game_mode)
                {
                    used[usize::from(off_hand)] = used[usize::from(off_hand)].saturating_add(1);
                }
            }
            Outbound::UseItem { .. } => {
                sequence = sequence.wrapping_add(1);
            }
            _ => {}
        }
    }
    debug_assert_eq!(
        broken,
        c.broken_now.len(),
        "a broken block without its dig packet"
    );
    for p in &c.broken_now[broken..] {
        sim.predict_air(p.x, p.y, p.z);
    }
    c.broken_now.clear();
    if used[0] > 0 {
        c.inv.consume_held(used[0]);
    }
    if used[1] > 0 {
        c.inv.consume_offhand(used[1]);
    }
}

/// The version's rules of a right click for [`HandsIo::rules`] (`Sim::place_rules`,
/// `Sim::air_use`), with what they read of the player.
struct ClickRules<'a, W: Sim + ?Sized> {
    sim: &'a W,
    inv: &'a ghast_inventory::Inventory,
    sneaking: bool,
    game_mode: GameMode,
    yaw: f32,
    pitch: f32,
    /// The eyes (the item uses in the air; unused by the behaviour's actions).
    eyes: Vec3,
    /// [`use_food_level`].
    food: i32,
    /// `abilities.creativeMode`.
    creative: bool,
}

/// [`ClickRules`] of a tick with the right button (out of the plain tick's way).
#[cold]
#[inline(never)]
fn click_rules<'a, W: Sim + ?Sized>(
    sim: &'a W,
    inv: &'a ghast_inventory::Inventory,
    pose: &Pose,
    game_mode: GameMode,
    abilities: &crate::common::Abilities,
    eyes: Vec3,
    food: i32,
) -> ClickRules<'a, W> {
    ClickRules {
        sim,
        inv,
        sneaking: pose.sneaking,
        game_mode,
        yaw: pose.yaw,
        pitch: pose.pitch,
        eyes,
        food,
        creative: abilities.creative_mode(),
    }
}

impl<W: Sim + ?Sized> hands::RightRules for ClickRules<'_, W> {
    fn place(
        &self,
        pos: ghast_protocol::BlockPos,
        face: crate::common::Face,
        cursor: [f32; 3],
        off_hand: bool,
    ) -> crate::sim::predict::PlaceRules {
        let inv = self.inv;
        self.sim.place_rules(&crate::sim::predict::PlaceQuery {
            pos,
            face,
            cursor,
            held: if off_hand { inv.offhand() } else { inv.held() },
            sneaking: self.sneaking,
            any_item: inv.held().is_some() || inv.offhand().is_some(),
            game_mode: self.game_mode,
            yaw: self.yaw,
            food: self.food,
        })
    }

    fn air(&self, off_hand: bool) -> crate::sim::predict::AirAnswer {
        let inv = self.inv;
        let Some(stack) = (if off_hand { inv.offhand() } else { inv.held() }) else {
            return crate::sim::predict::AirAnswer::Flags;
        };
        self.sim.air_use(&crate::sim::predict::AirQuery {
            off_hand,
            stack,
            inv,
            eyes: self.eyes,
            yaw: self.yaw,
            pitch: self.pitch,
            game_mode: self.game_mode,
            creative: self.creative,
        })
    }
}

/// 1.8 `SeedItem.use` / `CropItem.use` on the client: planting on the top of
/// its soil with air above uses one item at once (the server's set_slot follows later; it
/// sends none when the count already agrees). Applied to the `block_place` packets written
/// from `first` on. Other placements wait for the server's set_slot: predicting them needs
/// vanilla's full placement rules, and a wrong prediction would never be corrected.
fn predict_planting(c: &mut Core, world: &dyn WorldView, first: usize) {
    if !c.opts.caps.seed_planting_prediction || c.game_mode == GameMode::Creative {
        return;
    }
    let mut uses = 0u8;
    for o in &c.out[first..] {
        let Outbound::Place {
            pos,
            face: crate::common::Face::Up,
            held: Some(held),
            off_hand: false,
            ..
        } = o
        else {
            continue;
        };
        // Seed item → its soil (wheat, pumpkin, melon seeds, carrot, potato: farmland;
        // nether wart: soul sand).
        let soil = match held.id() {
            295 | 361 | 362 | 391 | 392 => 60,
            372 => 88,
            _ => continue,
        };
        let id = |y: i32| world.raw_block(pos.x, y, pos.z).map(|s| s >> 4);
        if held.count() > i32::from(uses) && id(pos.y) == Some(soil) && id(pos.y + 1) == Some(0) {
            uses += 1;
        }
    }
    if uses > 0 {
        c.inv.consume_held(uses);
    }
}

/// Whether the look `yaw`/`pitch` still points at every block dug or placed this tick (its
/// full cube, from the sent and the current feet, standing or sneaking eyes, with the old or the
/// new yaw) — the post-look check that keeps Grim's RotationPlace check satisfied — and is the
/// current look when the behaviour attacked or interacted with an entity this tick.
fn post_look_ok(c: &Core, world: &(impl Sim + ?Sized), yaw: f32, pitch: f32) -> bool {
    // Most ticks have no action: nothing to hold for.
    let (mut action, mut use_item) = (false, false);
    for o in &c.out {
        match o {
            // An attack or interact: the movement packet after it carries the pick's look.
            Outbound::UseEntity { .. } => return (yaw, pitch) == (c.pose.yaw, c.pose.pitch),
            Outbound::Dig {
                status: crate::common::DigStatus::Start | crate::common::DigStatus::Finish,
                ..
            }
            | Outbound::Place { .. }
            | Outbound::PlaceInside { .. } => action = true,
            Outbound::UseItem { .. } => use_item = true,
            _ => {}
        }
    }
    if !action && !use_item {
        return true;
    }
    let looks = [
        hands::look_vector(c.pose.yaw, pitch),
        hands::look_vector(yaw, pitch),
    ];
    let heights = [c.opts.caps.eye_height, c.opts.caps.sneak_eye_height];
    // A plain item use (no block) must not pick a block with the new look either: Grim
    // re-checks it like a place.
    if use_item && (yaw, pitch) != (c.pose.yaw, c.pose.pitch) {
        let rotations = [(c.pose.yaw, pitch), (yaw, pitch)];
        let picks = [c.sent.pos, c.pose.pos].iter().any(|o| {
            heights.iter().any(|h| {
                let eyes = Vec3::new(o.x, o.y + *h, o.z);
                rotations.iter().zip(&looks).any(|(r, l)| {
                    let t = world.crosshair_target(&PickQuery {
                        eyes,
                        rotation: *r,
                        look: *l,
                        held: None,
                        now: false,
                        creative: c.game_mode == GameMode::Creative,
                        player_bb: pick_box(*o),
                        entities: &[],
                    });
                    matches!(t, Crosshair::Block(Some(_)))
                })
            })
        });
        if picks {
            return false;
        }
    }
    c.out
        .iter()
        .filter_map(|o| match o {
            Outbound::Dig {
                status: crate::common::DigStatus::Start | crate::common::DigStatus::Finish,
                pos,
                ..
            }
            | Outbound::Place { pos, .. }
            | Outbound::PlaceInside { pos, .. } => Some(*pos),
            _ => None,
        })
        .all(|t| {
            [c.sent.pos, c.pose.pos].iter().all(|o| {
                heights.iter().any(|h| {
                    let eyes = Vec3::new(o.x, o.y + *h, o.z);
                    looks
                        .iter()
                        .any(|l| hands::ray_hits_cube(eyes, *l, t, ACTION_LOOK_REACH))
                })
            })
        })
}

/// The rotation of the key handling's crosshair pick: this tick's look, on 1.8 with the head
/// yaw of the last movement step ([`Capabilities::pick_head_yaw`]).
#[inline]
fn pick_rotation(c: &Core) -> (f32, f32) {
    match c.head_yaw {
        Some(y) if c.opts.caps.pick_head_yaw => (y, c.pose.pitch),
        _ => (c.pose.yaw, c.pose.pitch),
    }
}

/// The eye height of the crosshair pick: the pose's (1.12: gliding 0.4; 1.16.5: swimming,
/// gliding or a riptide spin 0.4, crouching 1.27) when the version's sim knows it, else the
/// standing / sneaking height.
#[inline]
fn pick_eye_height(sim: &(impl Sim + ?Sized), caps: &Capabilities, sneaking: bool) -> f64 {
    sim.eye_height().unwrap_or(if sneaking {
        caps.sneak_eye_height
    } else {
        caps.eye_height
    })
}

/// Reach of the post-look check (6 blocks).
const ACTION_LOOK_REACH: f64 = 6.0;

/// The behaviour's view of the client during one tick.
///
/// Reading is free; actions are written to the server in call order before this tick's
/// movement packet.
pub struct TickContext<'a> {
    core: &'a mut Core,
    world: &'a dyn Sim,
    held: Option<hands::HeldItem>,
    /// The sent-pose crosshair, picked on the first ask: nothing a behaviour does during its
    /// tick changes the sent pose, the game mode or the world.
    crosshair: std::cell::OnceCell<(Option<BlockHit>, Option<hands::EntityHit>)>,
    /// Vanilla's check of a dialog command (`verifyCommand`).
    commands: &'a dyn Fn(&str) -> crate::dialog::CommandCheck,
}

impl std::fmt::Debug for TickContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TickContext")
            .field("tick", &self.core.tick)
            .field("pose", &self.core.pose)
            .finish_non_exhaustive()
    }
}

impl TickContext<'_> {
    /// Ticks since the connection entered the play state.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.core.tick
    }

    /// The protocol version of this connection.
    #[must_use]
    pub fn version(&self) -> GameVersion {
        self.core.opts.caps.version
    }

    /// The client pose now (start of the tick, before this tick's rotation and movement).
    #[must_use]
    pub fn pose(&self) -> &Pose {
        &self.core.pose
    }

    /// The last pose written to the server: what it judges this tick's actions against.
    #[must_use]
    pub fn sent(&self) -> &Pose {
        &self.core.sent
    }

    /// The player's velocity now (blocks per tick): [`Pose::motion`] after the last movement
    /// step plus what arrived since — the server's velocity for our entity (knockback, a
    /// setback's velocity) and explosion pushes. This tick's movement step starts from it,
    /// after the slow-down of this tick's attacks (applied once the behaviour and the buttons
    /// are done, see [`TickContext::attack`]).
    #[must_use]
    pub fn velocity(&self) -> Vec3 {
        self.world.velocity_now()
    }

    /// The last movement step hit a wall (`horizontalCollision`: the move was cut on x or z).
    /// Vanilla stops a sprint on it (1.8 – 1.16.5; 26.x only on a head-on hit, the minor
    /// collisions keep it).
    #[must_use]
    pub fn horizontal_collision(&self) -> bool {
        self.world.collisions().0
    }

    /// The last movement step was cut vertically (`verticalCollision`: floor or ceiling).
    #[must_use]
    pub fn vertical_collision(&self) -> bool {
        self.world.collisions().1
    }

    /// Moving pistons ran into a case the physics model does not cover in the last tick (its
    /// packets and its movement step): 1.8 moving stairs, slabs, fences, walls, panes,
    /// trapdoors or iron bars next to the player (their moving box comes from bounds the model
    /// does not track); 1.8 a moving head's push whose outcome depends on the head plate a
    /// crosshair ray may have left on ticks the engine did not trace it (it traces the ray while
    /// blocks move or piston heads are within reach); 1.8 moving heads, slabs, stairs, fences,
    /// panes and trapdoors whose box comes from shared bounds another entity's client-side move
    /// or ray may have changed (items, orbs, projectiles, falling blocks, TNT, boats the player
    /// has boarded: without entity tracking, or with a tracker started after the join, the
    /// engine cannot rule them out, so it always assumes one); 1.8
    /// a push that meets a boat, a minecart,
    /// TNT, an end crystal, a fireball, a falling block, a rider or a ridden entity (with entity
    /// tracking the engine moves its copies of players, mobs and armor stands, which the
    /// crosshair then picks where vanilla draws them); 1.12.2 a piston touching an entity that
    /// rides or carries another or one of those solid objects; 1.16.5 one touching the boat the
    /// player just left; 1.16.5 a client shape update of a kind the model does not cover
    /// (redstone wire, vines, fire, bamboo, bells, note blocks, tripwire, kelp and nether vine
    /// stems, bubble columns next to a piston's writes); 26.1 / 26.2 a client shape update of a
    /// kind the model does not cover (doors, beds, chests, redstone wire, vines, fire, note
    /// blocks, ... next to a piston's writes), a piston next to a rider or a ridden entity or
    /// the boat the player left, moving blocks while the player rides. The
    /// simulation goes on with the model's result, so the pose may differ from vanilla's until
    /// the server corrects it. `false` while nothing moves. Not flagged: on 1.8 the player's own
    /// collision with a moving head whose box comes from a head plate a ray left on a tick the
    /// engine did not trace.
    #[must_use]
    pub fn piston_uncertain(&self) -> bool {
        self.world.piston_uncertain()
    }

    /// The flags byte (entity data index 0) the server last sent for our entity: 0x01 on
    /// fire, 0x02 sneaking, 0x08 sprinting, 0x10 using an item on 1.8 / swimming on 1.13+,
    /// 0x20 invisible, 0x80 gliding (1.9+). `None` before the server sent one (after a respawn
    /// too, unless the 26.x respawn keeps the entity data). Read without entity tracking.
    ///
    /// The client applies its sprint bit (and 1.9+ gliding, 1.13+ swimming) like vanilla's
    /// entity data: it sets the flag `isSprinting()` reads, not the sprint speed. Sneaking stays
    /// the input's.
    #[must_use]
    pub fn server_flags(&self) -> Option<u8> {
        self.world.server_flags()
    }

    /// The server's last flags byte for us has the sprint bit ([`TickContext::server_flags`];
    /// `false` before any).
    #[must_use]
    pub fn server_sprinting(&self) -> bool {
        self.server_flags().is_some_and(|f| f & 0x08 != 0)
    }

    /// Eye position of `pose` (standing or sneaking eye height of this version).
    #[must_use]
    pub fn eyes(&self, pose: &Pose) -> Vec3 {
        let v = self.core.opts.caps;
        pose.eyes(if pose.sneaking {
            v.sneak_eye_height
        } else {
            v.eye_height
        })
    }

    /// The world (loaded chunk columns and their blocks).
    #[must_use]
    pub fn world(&self) -> &dyn WorldView {
        self.world
    }

    /// 26.1: the client player's complete movement state as the physics holds it now (start of
    /// the tick): the attributes the server sent (movement speed, step height, jump strength,
    /// scale, ...), effects, abilities and the level's build height. Clone it to simulate
    /// ahead with `ghast_physics::modern::tick`. `None` on the other versions.
    #[cfg(ghast_modern)]
    #[must_use]
    pub fn modern_player(&self) -> Option<&ghast_physics::modern::PlayerState> {
        self.world.modern_player()
    }

    /// What happened since the previous tick.
    #[must_use]
    pub fn events(&self) -> &TickEvents {
        &self.core.current
    }

    /// Our entity id.
    #[must_use]
    pub fn entity_id(&self) -> i32 {
        self.core.entity_id
    }

    /// Arm swings (main and off hand) written so far in the session: every `arm_animation`,
    /// whether from [`TickContext::swing`], an action (place, dig, attack) or the held buttons
    /// (digging swings every tick). Includes this tick's written so far.
    #[must_use]
    pub fn swings(&self) -> u64 {
        self.core.swings + count_swings(&self.core.out)
    }

    /// Health, food, saturation and absorption.
    #[must_use]
    pub fn health(&self) -> Health {
        self.core.health
    }

    /// Our active status effects (from `entity_effect` / `remove_entity_effect`, without
    /// entity tracking), with their durations and the tick each arrived; a new player entity
    /// (join, respawn) has none. [`crate::common::ActiveEffect::remaining`] counts down like
    /// the vanilla client. Changes: [`TickEvents::effects`].
    #[must_use]
    pub fn effects(&self) -> &[crate::common::ActiveEffect] {
        &self.core.active_effects
    }

    /// The world's spawn point from the server's last `spawn_position` (`None` before one).
    #[must_use]
    pub fn spawn_position(&self) -> Option<&crate::common::SpawnPoint> {
        self.core.spawn_point.as_ref()
    }

    /// The scoreboard teams (only with [`Interests::TEAMS`]; `None` without it).
    #[must_use]
    pub fn teams(&self) -> Option<&crate::teams::Teams> {
        self.core.teams.as_deref()
    }

    /// What the HUD shows now: boss bars, title, subtitle, action bar, the tab list's header
    /// and footer (only with [`Interests::HUD`]; `None` without it). See [`crate::hud`].
    #[must_use]
    pub fn hud(&self) -> Option<&crate::hud::Hud> {
        self.core.hud.as_deref()
    }

    /// The tick (as [`TickContext::tick`]) in which the behaviour first saw our last hurt
    /// ([`TickEvents::hurt`]); `None` before one and for a new player entity.
    #[must_use]
    pub fn last_hurt_tick(&self) -> Option<u64> {
        self.core.last_hurt
    }

    /// The world's time: game time and the dimension's time of day (`update_time`, counted on
    /// between the server's updates); `None` before the first update.
    #[must_use]
    pub fn world_time(&self) -> Option<crate::common::WorldTime> {
        self.core.clocks.world_time(self.core.day_clock)
    }

    /// The player is dead (waiting for [`TickContext::respawn`]).
    #[must_use]
    pub fn is_dead(&self) -> bool {
        self.core.dead
    }

    /// Game mode.
    #[must_use]
    pub fn game_mode(&self) -> GameMode {
        self.core.game_mode
    }

    /// Abilities as the server sent them.
    #[must_use]
    pub fn abilities(&self) -> Abilities {
        self.core.abilities
    }

    /// The server allows flight.
    #[must_use]
    pub fn can_fly(&self) -> bool {
        self.core.abilities.may_fly()
    }

    /// The selected hotbar slot (0 … 8).
    #[must_use]
    pub fn held_slot(&self) -> u8 {
        self.core.held_slot
    }

    /// Id of the open container window, if the server opened one.
    #[must_use]
    pub fn open_window(&self) -> Option<i32> {
        (self.core.open_window != 0).then_some(self.core.open_window)
    }

    /// The current dimension (`"0"` / `"-1"` / `"1"` on 1.8, the world name on 1.16).
    #[must_use]
    pub fn dimension(&self) -> &str {
        &self.core.dimension
    }

    /// The movement controls recorded for this tick.
    #[must_use]
    pub fn controls(&self) -> Controls {
        self.core.controls
    }

    /// The rotation target.
    #[must_use]
    pub fn aim(&self) -> (f32, f32) {
        self.core.rotation.target()
    }

    // ---- actions: written now, before this tick's movement packet ----

    /// Sends a chat line or command (truncated to the version's limit, 100 / 256 UTF-16
    /// units, like vanilla).
    pub fn chat(&mut self, text: impl Into<String>) {
        self.core.out.push(Outbound::Chat(text.into()));
    }

    /// Asks the server to complete `text` (`tab_complete` / `command_suggestion`, written now)
    /// and returns the request's number; the answer arrives as a
    /// [`crate::hud::TabCompletion`] with that number in [`TickEvents::tab_completions`] on a
    /// later tick.
    ///
    /// The request is raw: what vanilla would ask for is the caller's business. A 1.13+
    /// client completes most of a command itself from the server's command tree and asks the
    /// server only at argument nodes whose suggestion type is `minecraft:ask_server` in the
    /// server's `declare_commands` tree (the client's command tree, kept for chat signing,
    /// does not model suggestions), sending the whole line with its leading `/`; the
    /// 1.8 – 1.12.2 chat screen sends the line as typed and completes its last word. The
    /// transaction id is the one vanilla would use (`pendingSuggestionsId`: 0 again once the
    /// pending request was answered). Servers refuse texts over 32500 characters (26.x) and
    /// may rate-limit requests.
    pub fn tab_complete(&mut self, text: impl Into<String>) -> u32 {
        self.tab_complete_with(text, false, None)
    }

    /// [`TickContext::tab_complete`] with the 1.8 – 1.12.2 extras: `assume_command` (1.12.2,
    /// completion as a command without the leading `/`, as command blocks ask) and the block
    /// the crosshair is on (the legacy chat screen sends it; servers complete coordinates
    /// with it). Newer versions do not send them.
    pub fn tab_complete_with(
        &mut self,
        text: impl Into<String>,
        assume_command: bool,
        block: Option<ghast_protocol::BlockPos>,
    ) -> u32 {
        let text = text.into();
        let (request, id) = self.core.tabs.request(&text);
        self.core.out.push(Outbound::TabComplete {
            id,
            text,
            assume_command,
            block,
        });
        request
    }

    /// Asks the server to respawn the player. Only sent while dead; returns whether it was.
    pub fn respawn(&mut self) -> bool {
        if self.core.dead {
            self.core.out.push(Outbound::Respawn);
            true
        } else {
            false
        }
    }

    /// Selects a hotbar slot (0 … 8); sends `held_item_slot` when it changes. Out-of-range
    /// slots are ignored. After the server set the held slot (not echoed yet), another slot
    /// sends the echo first and then the new slot, as a hotbar key after vanilla's slot sync
    /// followed by a click does (oracle `slot_server_then_key`).
    pub fn select_slot(&mut self, slot: u8) {
        if slot < 9 {
            // The server changed the slot since the last sync: its echo goes first, as the
            // tick's `syncSelectedSlot` sends it before a hotbar key changes the slot again
            // (without it the server would keep its slot while ours is the old one).
            if self.core.held_slot != slot {
                self.echo_server_slot();
            }
            if self.core.held_slot != slot {
                // 1.8 – 1.16.5: the use ends in the player tick after the key handling
                // (`use_mark`).
                if self.core.opts.caps.use_stop == crate::version::UseStop::AtSelect {
                    self.core.hands.stop_using();
                }
                // 1.12: the cooldown resets in that player tick too (`cooldown_held`).
                if self.core.opts.caps.cooldown_reset == crate::version::CooldownReset::AtSelect {
                    self.core.hands.ticks_since_swing = 0;
                }
            }
            self.core.held_slot = slot;
            self.core.inv.select(slot);
            if self.core.sent_slot != slot {
                self.core.sent_slot = slot;
                self.core.out.push(Outbound::HeldSlot(i16::from(slot)));
            }
        }
    }

    /// Whether the right button's outcome on a mob follows the mob's real state: `true` when
    /// the tracker keeps the entity data ([`Interests::ENTITIES`]). Without it a click on a
    /// mob is judged as on a fresh one (adult, untamed, unsheared, white, unsaddled): a
    /// sheared sheep, a baby, a saddled pig or a tamed wolf can then get packets or a stack
    /// change the real client would not make. Paintings, vehicles, armor stands and other
    /// objects do not depend on it.
    #[must_use]
    pub fn mob_state_known(&self) -> bool {
        self.world.entities().is_some_and(|e| e.config().metadata)
    }

    /// Swings the arm (`arm_animation`; 26.3, which has no serverbound swing: `punch`, the
    /// packet its attack and dig clicks send) and nothing else. Vanilla's left click on air also
    /// starts the 10-tick miss delay outside creative (no click until it ran out or the button
    /// is released; 1.9+ resets the attack cooldown too): the left button of
    /// [`TickContext::set_buttons`] models that, this swing does not.
    pub fn swing(&mut self) {
        let caps = self.core.opts.caps;
        self.core.out.push(attack_swing(caps));
    }

    /// The drop key outside a screen (`MinecraftClient.handleInputEvents`): a `player_action`
    /// that drops one item of the held stack, or the whole stack with `whole_stack` (the key
    /// with control held), written now. It goes out with an empty hand too, like vanilla.
    /// 1.16.5 and 26.x predict it as vanilla does (`ClientPlayerEntity.dropSelectedItem`,
    /// `LocalPlayer.drop`): the item leaves the held slot at once (the server's `set_slot`
    /// then confirms or corrects it) and, when one did, the main arm swings (`arm_animation`
    /// after the drop); a use of the held item ends with its stack. 1.8.9 and 1.12.2 send the
    /// drop alone and wait for the server's slot update. A held slot the server set since the
    /// last sync is echoed first (vanilla syncs the slot before its key handling; 26.3's
    /// `dropItem` syncs it again). Refused (nothing sent, `false`) while a screen is open (a
    /// window, the player inventory, a dialog: vanilla's keys then go to the screen), while
    /// dead, or in spectator mode.
    pub fn drop_held(&mut self, whole_stack: bool) -> bool {
        if !self.keys_reach_player() {
            return false;
        }
        self.echo_server_slot();
        let c = &mut *self.core;
        c.out.push(Outbound::Dig {
            status: if whole_stack {
                crate::common::DigStatus::DropStack
            } else {
                crate::common::DigStatus::DropItem
            },
            pos: ghast_protocol::BlockPos::new(0, 0, 0),
            face: crate::common::Face::Down,
        });
        let before = c.hands.dig_follows_held().then(|| c.inv.held().cloned());
        if c.opts.caps.drop_prediction && c.inv.drop_held(whole_stack) {
            if let Some(before) = before {
                c.hands.held_changed_in_place(before.as_ref(), c.inv.held());
            }
            if c.inv.held().is_none() && c.hands.use_item().is_some_and(|(off, _)| !off) {
                // tickActiveItemStack / updatingUsingItem: the used stack is gone.
                c.hands.stop_using();
            }
            if c.opts.caps.sends_swing {
                c.out.push(Outbound::Swing);
            }
            // A dig or place later in this tick sees the new hand, as in vanilla's key order.
            self.held = held_item(&self.core.inv, self.world);
        }
        true
    }

    /// The swap-hands key outside a screen (1.9+): a `player_action` that swaps the main- and
    /// off-hand stacks, written now. Like vanilla the client predicts nothing: both stacks
    /// come back in the server's slot updates (1.16.5: a use of the main or off hand then ends
    /// unless that hand still holds the used item). Sent while an item is in use too, as
    /// vanilla does. Refused (nothing sent, `false`) on 1.8.9 (no off hand), while a screen is
    /// open, while dead, or in spectator mode.
    pub fn swap_hands(&mut self) -> bool {
        if !self.core.opts.caps.combat_1_9 || !self.keys_reach_player() {
            return false;
        }
        self.echo_server_slot();
        self.core.out.push(Outbound::Dig {
            status: crate::common::DigStatus::SwapHands,
            pos: ghast_protocol::BlockPos::new(0, 0, 0),
            face: crate::common::Face::Down,
        });
        true
    }

    /// A held slot the server set since the last sync goes back first: vanilla's tick syncs
    /// the slot (`ensureHasSentCarriedItem` / `syncSelectedSlot`) before its key handling, so a
    /// key action of the same tick follows the echo.
    fn echo_server_slot(&mut self) {
        let c = &mut *self.core;
        if c.slot_from_server {
            c.slot_from_server = false;
            if c.sent_slot != c.held_slot {
                c.sent_slot = c.held_slot;
                c.out.push(Outbound::HeldSlot(i16::from(c.held_slot)));
            }
        }
    }

    /// Vanilla handles the drop and swap keys only without a screen and for a living,
    /// non-spectator player.
    fn keys_reach_player(&self) -> bool {
        let c = &*self.core;
        !c.inv.gui_open() && c.dialog.is_none() && !c.dead && c.game_mode != GameMode::Spectator
    }

    /// Escape hatch: queues a serverbound play packet the behaviour encoded itself (`id` and
    /// `body` of this session's protocol version, see [`TickContext::version`]), written as
    /// given in call order with the other actions, before this tick's movement packet.
    /// **You are responsible for protocol correctness**: the client does not look at it, so a
    /// packet that changes state it models (movement, held slot, windows, digging) makes the
    /// client and the server disagree.
    pub fn send_raw(&mut self, id: i32, body: impl Into<bytes::Bytes>) {
        self.core
            .out
            .push(Outbound::Raw(ghast_protocol::RawPacket::new(
                id,
                body.into(),
            )));
    }

    /// [`TickContext::send_raw`] with a generated packet type (e.g. from
    /// `ghast::protocol::v26_2::play::serverbound`); it must belong to this session's version.
    /// Refused (nothing queued) unless it is a serverbound play packet.
    pub fn send_packet<P: ghast_protocol::Packet>(
        &mut self,
        packet: &P,
    ) -> Result<(), ghast_protocol::EncodeError> {
        if P::STATE != ghast_protocol::State::Play
            || P::DIRECTION != ghast_protocol::Direction::Serverbound
        {
            return Err(ghast_protocol::EncodeError::Invalid(
                "not a serverbound play packet",
            ));
        }
        let mut body = bytes::BytesMut::new();
        packet.encode(&mut body)?;
        self.send_raw(P::ID, body.freeze());
        Ok(())
    }

    /// Ends the session after this tick's packets are written.
    pub fn disconnect(&mut self, reason: impl Into<String>) {
        self.core.quit = Some(reason.into());
    }

    // ---- intent for this tick's movement step ----

    /// Rotation target for this tick: the client turns toward it in whole mouse counts
    /// (at most 14° yaw / 10.5° pitch per tick). Call it every tick you want to turn.
    pub fn set_aim(&mut self, yaw: f32, pitch: f32) {
        self.core.rotation.set_target(yaw, pitch);
        self.core.aimed = true;
    }

    /// Movement keys from now on (kept until changed); the physics turns them into movement
    /// like vanilla's `Input` (sneaking scales walking by 0.3).
    pub fn set_controls(&mut self, controls: Controls) {
        self.core.controls = controls;
    }

    /// The inventory: player slots, cursor, the open window, the pending click.
    #[must_use]
    pub fn inventory(&self) -> &ghast_inventory::Inventory {
        &self.core.inv
    }

    /// Clicks in the open screen (`window_click`, written now). Refused (nothing sent) while
    /// the player is dead ([`ClickRefused::Dead`]), while the player is turning (the look changed in the last movement step or an aim is set for
    /// this tick: clicks only while still) or when the inventory refuses it (one click in
    /// flight, same-tick packet order, unpredictable result, …). The result arrives in
    /// [`TickEvents::inventory`] on a later tick.
    pub fn click(&mut self, click: ghast_inventory::Click) -> Result<ClickTicket, ClickRefused> {
        self.still()?;
        let o = self
            .core
            .inv
            .click(click)
            .map_err(ClickRefused::Inventory)?;
        // the screen's own packets of this click (1.16.5 anvil rename_item) go first
        for s in self.core.inv.take_screen_packets() {
            self.core.out.push(Outbound::Inventory(s));
        }
        let ticket = match &o {
            ghast_inventory::Outgoing::Click(p) => ClickTicket {
                window_id: i32::from(p.window_id),
                action: p.action,
            },
            // 26.x: no confirm exists; the inventory reports the click under ghast's own
            // action number once it settled (or the server corrected it).
            ghast_inventory::Outgoing::ContainerClick(p) => ClickTicket {
                window_id: p.window_id,
                action: p.action,
            },
            // the 26.x creative screen's packets: applied at once, no result will follow
            _ => ClickTicket {
                window_id: -1,
                action: -1,
            },
        };
        self.core.out.push(Outbound::Inventory(o));
        Ok(ticket)
    }

    /// Whether [`TickContext::click`] would refuse right now for a reason other than the click
    /// itself, without sending or changing anything: [`ClickRefused::Dead`],
    /// [`ClickRefused::Turning`] (the look changed in the last movement step, or an aim is set
    /// for this tick — check after this tick's `set_aim`), or the inventory's own reason
    /// ([`ghast_inventory::Inventory::can_click`]: a click in flight, a resync, a click or open
    /// earlier in this tick, no screen open).
    pub fn can_click(&self) -> Result<(), ClickRefused> {
        self.still()?;
        self.core.inv.can_click().map_err(ClickRefused::Inventory)
    }

    /// Clicks and opening the inventory need a living player that is not turning.
    fn still(&self) -> Result<(), ClickRefused> {
        if self.core.dead {
            return Err(ClickRefused::Dead);
        }
        if self.core.turned || self.core.aimed {
            return Err(ClickRefused::Turning);
        }
        Ok(())
    }

    /// Renames the item in the open anvil (26.1 `rename_item`, written now; nothing is sent
    /// when the name did not change or the input slot is empty). An empty name removes a
    /// custom name.
    pub fn anvil_rename(&mut self, name: &str) -> Result<(), ClickRefused> {
        if let Some(o) = self
            .core
            .inv
            .anvil_rename(name)
            .map_err(ClickRefused::Inventory)?
        {
            self.core.out.push(Outbound::Inventory(o));
        }
        Ok(())
    }

    /// Selects a banner pattern in the open loom (26.1 `container_button_click`, written now;
    /// nothing is sent for a pattern the loom does not offer).
    pub fn select_loom_pattern(&mut self, index: i32) -> Result<(), ClickRefused> {
        #[cfg(ghast_modern)]
        if let Some(o) = self
            .core
            .inv
            .select_loom_pattern_modern(index)
            .map_err(ClickRefused::Inventory)?
        {
            self.core.out.push(Outbound::Inventory(o));
        }
        #[cfg(not(ghast_modern))]
        let _ = index;
        Ok(())
    }

    /// 1.8 – 1.16.5: what the open mount screen's saddle and armor slots take, read off the
    /// mount entity (see [`ghast_inventory::Inventory::set_mount_rules`]); until then clicks that
    /// need them (a saddle, horse armor or carpet into those slots) are refused. Nothing is sent.
    pub fn set_mount_rules(&mut self, rules: Option<ghast_inventory::MountRules>) {
        self.core.inv.set_mount_rules(rules);
    }

    /// 1.16.5: presses a menu button the way its screen does (stonecutter recipe, loom pattern,
    /// lectern page / take book; `enchant_item` written now when the menu takes it). The
    /// stonecutter and the loom update their result like the client.
    pub fn click_button(&mut self, index: i32) -> Result<(), ClickRefused> {
        if let Some(o) = self
            .core
            .inv
            .click_button(index)
            .map_err(ClickRefused::Inventory)?
        {
            self.core.out.push(Outbound::Inventory(o));
        }
        Ok(())
    }

    /// Selects a trade in the open villager screen (1.8 / 1.12 `MC|TrSel`, 1.16.5 / 26.1
    /// `select_trade`, written now; the output is looked up again for that offer and, from
    /// 1.16.5 on, the payment slots are refilled like the real screen).
    pub fn select_trade(&mut self, index: i32) -> Result<(), ClickRefused> {
        let o = self
            .core
            .inv
            .select_trade(index)
            .map_err(ClickRefused::Inventory)?;
        self.core.out.push(Outbound::Inventory(o));
        Ok(())
    }

    /// Opens the player inventory GUI (1.8: the "open inventory" client command; 1.16: nothing
    /// is sent). Window 0 clicks need it open. Refused like [`TickContext::click`] while the
    /// player is dead or turning (a screen opened mid-turn would refuse every click until the
    /// player is still anyway).
    pub fn open_inventory(&mut self) -> Result<(), ClickRefused> {
        self.still()?;
        // The keys held from now are released by the new screen (1.16.5 passes later presses).
        self.core.screen_keys = None;
        if let Some(o) = self
            .core
            .inv
            .open_inventory()
            .map_err(ClickRefused::Inventory)?
        {
            self.core.out.push(Outbound::Inventory(o));
        }
        // 1.8 – 1.16.5 creative mode: the creative screen's listener broadcasts right after
        let echo = self.core.inv.take_creative_echo_legacy();
        if !echo.is_empty() {
            self.core
                .out
                .push(Outbound::Inventory(ghast_inventory::Outgoing::Creative(
                    echo,
                )));
        }
        Ok(())
    }

    /// Closes the open GUI (`close_window` with its id; 0 for the player inventory).
    pub fn close_window(&mut self) -> Result<(), ClickRefused> {
        let o = self.core.inv.close().map_err(ClickRefused::Inventory)?;
        self.core.out.push(Outbound::Inventory(o));
        // Vanilla closeHandledScreen: the container ends on the client too.
        self.core.open_window = 0;
        Ok(())
    }

    /// Mouse buttons from now on (kept until changed; released by a join, a respawn or an
    /// open window). Left held mines what the crosshair is on, right held uses / places
    /// (vanilla's key processing, after the behaviour and before the movement packet).
    /// A left press on air (or on nothing in reach) starts vanilla's 10-tick miss delay
    /// outside creative: no attack or dig until it ran out, and releasing the button ends it.
    /// A new right press needs a released tick before it; held, right re-uses every 4 ticks.
    /// On 1.8 / 1.12 a use the held button restarts in the tick of a finish is ended by the
    /// server's stack update a tick later, as in the real client, while the server keeps
    /// using ([`crate::common::UseEvent::Interrupted`]): release the button for one tick on
    /// [`crate::common::UseEvent::Finished`] when that matters.
    ///
    /// A right click on a mob follows the mob's state only with the entity data tracked
    /// ([`TickContext::mob_state_known`]); otherwise it is judged as on a fresh mob.
    ///
    /// **Entities are invisible without entity tracking** ([`Interests::ENTITIES`] or
    /// [`Interests::ENTITY_TRACKING`]): the crosshair then sees blocks only (a player or mob in
    /// front of the block does not stop the dig and cannot be attacked) and nothing pushes the
    /// bot. Ask for one of the interests when other entities matter.
    pub fn set_buttons(&mut self, buttons: Buttons) {
        self.core.buttons = buttons;
    }

    /// **Not vanilla when off**: whether other entities push the player from now on (default
    /// on, see [`crate::Client::entity_push`]). Takes effect on this tick's entity ticks; a
    /// no-op without entity tracking ([`Interests::ENTITIES`] or
    /// [`Interests::ENTITY_TRACKING`]: no entities are known, so nothing pushes) and on 1.8.9,
    /// whose client never pushes the player.
    pub fn set_entity_push(&mut self, on: bool) {
        self.core.entity_push = on;
    }

    /// Whether other entities push the player ([`TickContext::set_entity_push`]).
    #[must_use]
    pub fn entity_push(&self) -> bool {
        self.core.entity_push
    }

    /// The dialog the server has open now (26.1+, only with [`Interests::DIALOGS`]; see
    /// [`crate::dialog`]).
    #[must_use]
    pub fn dialog(&self) -> Option<&crate::dialog::Dialog> {
        self.core.dialog.as_deref()
    }

    /// Dialogs the server showed and closed since the behaviour's previous tick, in arrival
    /// order (26.1+, only with [`Interests::DIALOGS`]; [`TickContext::dialog`] is the one open
    /// now). Like [`TickContext::events`], kept while the behaviour is on hold.
    #[must_use]
    pub fn dialog_events(&self) -> &[crate::dialog::DialogEvent] {
        &self.core.dialogs
    }

    /// Answers the open dialog the way vanilla does for that button (or Escape): the packets
    /// vanilla sends are written now, in call order with the other actions (`chat_command`
    /// for a command that needs no confirmation, `custom_click_action` for a custom action;
    /// client-only actions send nothing), and the dialog closes, stays or is replaced as its
    /// `after_action` and the action say.
    pub fn answer_dialog(
        &mut self,
        answer: &crate::dialog::DialogAnswer,
    ) -> Result<crate::dialog::DialogOutcome, crate::dialog::DialogRefused> {
        use crate::dialog::{CommandCheck, DialogOutcome, DialogRefused, DialogSent, Effect, Next};
        let d = self.core.dialog.clone().ok_or(DialogRefused::NoDialog)?;
        let (effect, mut next) = crate::dialog::resolve(&d, answer)?;
        let sent = match effect {
            Effect::Nothing => DialogSent::Nothing,
            Effect::Custom { id, payload } => {
                self.core.out.push(Outbound::CustomClickAction {
                    id: id.clone(),
                    payload: crate::dialog::payload_nbt(payload.as_ref()),
                });
                DialogSent::Custom(id)
            }
            Effect::Command(command) => match ((self.commands)(&command), answer.confirms()) {
                (CommandCheck::NoIssues, _)
                | (CommandCheck::ParseErrors | CommandCheck::PermissionsRequired, true) => {
                    self.core.out.push(Outbound::DialogCommand(command.clone()));
                    DialogSent::Command(command)
                }
                (CommandCheck::SignatureRequired, true) => {
                    // "Suggest command": the player sends it from the chat line.
                    self.core.out.push(Outbound::Chat(format!("/{command}")));
                    DialogSent::Command(command)
                }
                (check, _) => {
                    // The confirmation screen returns to the dialog when cancelled.
                    next = Next::Stay;
                    DialogSent::CommandHeld { command, check }
                }
            },
        };
        let (open, waiting) = match next {
            Next::Stay => (Some(d.clone()), false),
            Next::Closed => (None, false),
            Next::Waiting => (None, true),
            Next::Open(n) => (Some(n), false),
        };
        if let Some(n) = &open
            && !Arc::ptr_eq(n, &d)
        {
            self.core
                .dialogs_pending
                .push(crate::dialog::DialogEvent::Shown(n.clone()));
        }
        self.core.dialog = open.clone();
        Ok(DialogOutcome {
            sent,
            open,
            waiting,
        })
    }

    /// The buttons held.
    #[must_use]
    pub fn buttons(&self) -> Buttons {
        self.core.buttons
    }

    /// The crosshair as the server judges it: vanilla's pick (block at the game mode's reach,
    /// then the entity ray) along the **sent** look from the sent eyes.
    fn sent_crosshair(&self) -> (Option<BlockHit>, Option<hands::EntityHit>) {
        *self.crosshair.get_or_init(|| self.pick_sent())
    }

    fn pick_sent(&self) -> (Option<BlockHit>, Option<hands::EntityHit>) {
        let s = &self.core.sent;
        let v = self.core.opts.caps;
        let eye = pick_eye_height(self.world, v, s.sneaking);
        let eyes = Vec3::new(s.pos.x, s.pos.y + eye, s.pos.z);
        let mut list = PickList::default();
        list.fill(self.world, v, eyes);
        let t = self.world.crosshair_target(&PickQuery {
            eyes,
            rotation: (s.yaw, s.pitch),
            look: hands::look_vector(s.yaw, s.pitch),
            held: None,
            now: false,
            creative: self.core.game_mode == GameMode::Creative,
            player_bb: pick_box(s.pos),
            entities: &list.entities,
        });
        list.split(t, eyes)
    }

    /// The block the crosshair is on as the server judges it (from the sent pose): `None` when
    /// nothing is in reach or an entity is in front of it.
    ///
    /// **Entities count only with [`Interests::ENTITIES`]:** without entity tracking this is a
    /// block pick that looks through players and mobs (and nothing pushes the bot).
    #[must_use]
    pub fn target(&self) -> Option<BlockHit> {
        self.sent_crosshair().0
    }

    /// The tracked entities (behaviours that ask for [`Interests::ENTITIES`]).
    #[must_use]
    pub fn entities(&self) -> Option<&ghast_entity::Entities> {
        self.world.entities()
    }

    /// The entity the crosshair is on as the server judges it (from the sent pose; vanilla's
    /// pick: within 3 blocks outside creative, nearer than the block hit, boxes grown by the
    /// type's targeting margin, each entity's box at its drawn position,
    /// [`ghast_entity::Entity::drawn_bounding_box`], as the vanilla client interpolates it).
    /// [`TickContext::attack`] checks this pick; a tick with an attack or interact keeps its
    /// look (the movement packet after it carries the pick's look). The buttons pick from the
    /// client's current position with this tick's look (after this tick's turn):
    /// [`TickContext::press_preview`] gives their exact result.
    #[must_use]
    pub fn target_entity(&self) -> Option<hands::EntityHit> {
        self.sent_crosshair().1
    }

    /// What a press of `button` would act on in this tick's key handling, computed exactly
    /// as that key handling will (it runs after the behaviour's tick and the turn, before the
    /// movement step): vanilla's crosshair pick from the client's current position — the
    /// position of the last movement step, not [`TickContext::sent`] — with this tick's look
    /// ([`TickContext::planned_look`]: call [`TickContext::set_aim`] first; on 1.8 with the
    /// yaw before the turn, the head yaw vanilla's pick reads), the held item
    /// and each entity at its drawn position, then the button's rules (an entity wins over a
    /// block; a block hit on a block broken earlier in this tick or on air counts as none).
    /// It says what a press acts on, not whether the key handling presses at all this tick
    /// (the miss delay, a block being broken, a use in progress, a 4-tick right-click delay,
    /// an open screen or death hold it back). Actions later in this tick that change the
    /// world, the held slot or the entities can change the result.
    ///
    /// [`TickContext::target_entity`] is the server's view of the same pick (from the sent
    /// pose, without the held item): it equals this pick when the last movement packet
    /// carried the current position and look and nothing moved since. Use this one to decide
    /// on a right press that must not interact with an entity.
    #[must_use]
    pub fn press_preview(&self, button: hands::Button) -> hands::PressOutcome {
        use hands::PressOutcome;
        let c = &*self.core;
        let caps = c.opts.caps;
        let eye = pick_eye_height(self.world, caps, c.pose.sneaking);
        let eyes = Vec3::new(c.pose.pos.x, c.pose.pos.y + eye, c.pose.pos.z);
        let mut list = PickList::default();
        list.fill(self.world, caps, eyes);
        let (mut yaw, pitch) = self.planned_look();
        if c.opts.caps.pick_head_yaw
            && let Some(y) = c.head_yaw
        {
            yaw = y;
        }
        let t = self.world.crosshair_target(&PickQuery {
            eyes,
            rotation: (yaw, pitch),
            look: hands::look_vector(yaw, pitch),
            held: c.inv.held().and_then(|s| u16::try_from(s.id()).ok()),
            now: true,
            creative: c.game_mode == GameMode::Creative,
            player_bb: pick_box(c.pose.pos),
            entities: &list.entities,
        });
        match list.split(t, eyes) {
            (_, Some(e)) => return PressOutcome::Entity(e),
            (Some(hit), None)
                if !c.broken_now.contains(&hit.pos)
                    && self
                        .world
                        .block_query(hit.pos.x, hit.pos.y, hit.pos.z)
                        .is_some_and(|b| !b.air) =>
            {
                return PressOutcome::Block(hit);
            }
            _ => {}
        }
        let has_item = c.inv.held().is_some() || (caps.combat_1_9 && c.inv.offhand().is_some());
        match button {
            hands::Button::Right if has_item && c.game_mode != GameMode::Spectator => {
                PressOutcome::Item
            }
            _ => PressOutcome::Nothing,
        }
    }

    /// Attacks `entity` (`use_entity` attack and the arm swing in the version's order; 1.16
    /// resets the attack cooldown). Refused (`false`, nothing sent) while dead and unless the
    /// sent crosshair is on that entity.
    ///
    /// Like vanilla's `PlayerEntity.attack` (the left button's attacks too), a hit the client
    /// counts as landed — another player, a boat, a minecart, an end crystal (never a mob) —
    /// with knockback slows the bot before this tick's movement: velocity x / z × 0.6 and the
    /// sprint ends (it starts again in the same step while the sprint key is held, without a
    /// packet). Knockback is the held item's Knockback level (1.8 – 1.16.5; the 26.x client
    /// has none) plus one for a sprint attack, which 1.9+ grants only at an attack strength
    /// above 0.9. Grim predicts the same slow-down.
    pub fn attack(&mut self, entity: i32) -> bool {
        if self.core.dead || self.target_entity().is_none_or(|e| e.id != entity) {
            return false;
        }
        let world = self.world;
        let blocks = |x: i32, y: i32, z: i32| world.block_query(x, y, z);
        let blocked = |p: ghast_protocol::BlockPos, f: crate::common::Face, id: u16| {
            world.place_suppressed(p, f, id)
        };
        let c = &mut *self.core;
        let modern = c.opts.caps.combat_1_9;
        let mut placed = false;
        // right clicks on blocks: the version's oracle-proven rules (`Sim::place_rules`)
        let rules = ClickRules {
            sim: world,
            inv: &c.inv,
            sneaking: c.pose.sneaking,
            game_mode: c.game_mode,
            yaw: c.pose.yaw,
            pitch: c.pose.pitch,
            eyes: Vec3::new(0.0, 0.0, 0.0),
            food: use_food_level(c),
            creative: c.abilities.creative_mode(),
        };
        let mut io = HandsIo {
            blocks: &blocks,
            target: None,
            held: self.held,
            held_stack: None,
            inv_version: c.inv.version(),
            food: use_food_level(c),
            off_held: None,
            off_stack: None,
            entity: None,
            factors: DigFactors::default(),
            sneaking: c.pose.sneaking,
            out: &mut c.out,
            broken: &mut c.broken_now,
            placed: &mut placed,
            spectator: c.game_mode == GameMode::Spectator,
            caps: c.opts.caps,
            creative: c.game_mode == GameMode::Creative,
            creative_dig: c.game_mode == GameMode::Creative && c.opts.caps.creative_instant_dig,
            place_blocked: &blocked,
            rules: &rules,
        };
        if !modern {
            io.out.push(Outbound::Swing);
        }
        c.hands.attack(entity, &mut io);
        if modern {
            c.out.push(attack_swing(c.opts.caps));
        }
        true
    }

    /// 1.16 attack strength 0 … 1 for an attack speed (4.0 for an empty hand, swords 1.6,
    /// axes 0.8–1.0); 1.0 on 1.8 (no cooldown).
    #[must_use]
    pub fn attack_strength(&self, attack_speed: f64) -> f32 {
        if self.core.opts.caps.combat_1_9 {
            self.core.hands.attack_strength(attack_speed)
        } else {
            1.0
        }
    }

    /// The block being broken with the left button and its progress 0 … 1.
    #[must_use]
    pub fn mining(&self) -> Option<(ghast_protocol::BlockPos, f32)> {
        self.core.hands.mining()
    }

    /// Blocks broken so far (finish sent).
    #[must_use]
    pub fn broken(&self) -> u64 {
        self.core.hands.broken
    }

    /// Using the held item (eating, blocking, drawing a bow): movement input is slowed.
    #[must_use]
    pub fn using_item(&self) -> bool {
        self.core.hands.using_item()
    }

    /// 1.19+ (26.1 – 26.3): the block-prediction sequence number of the last predicting packet
    /// written so far (`block_dig` start / finish, `block_place`, `use_item` each take the
    /// next one; it restarts at 0 in a new level), the number the server's
    /// `block_changed_ack` answers with (the client then restores the blocks it broke in those
    /// predictions to the server's state). `None` on 1.8.9 – 1.16.5. The packets this tick
    /// writes are not counted yet ([`TickView::outbound`] lists them).
    #[must_use]
    pub fn prediction_sequence(&self) -> Option<i32> {
        self.core.sequence
    }

    /// The vehicle the player rides (26.1 boats and rafts; 1.16.5, 1.12.2 and 1.8.9 boats with
    /// entity tracking: boarded when the server's `set_passengers` (1.8.9: `attach_entity`)
    /// names the player, e.g. after a right click on the boat with the crosshair on it; the
    /// client then moves the boat with the movement keys). Leave it with the sneak key (on
    /// 1.12.2 and 1.8.9 the server takes the player off). `None` when not riding.
    ///
    /// Living mounts (horse family, pig, strider, camel, happy ghast, nautilus, llama) and
    /// minecarts are reported the same way, with [`crate::common::Vehicle::controlled`] telling
    /// whether the client moves it from the keys. Everything riding needs is the normal
    /// controls: board with a right click on the entity ([`TickContext::set_buttons`] with the
    /// crosshair on it, [`TickContext::target_entity`]); steer with the movement keys and the
    /// look; sprint with the sprint key (a camel); the jump key held and released charges and
    /// releases the jump bar (horse family jump, camel / nautilus dash: one tenth per held
    /// tick after the press, full after 10; the client sends the riding jump on the release);
    /// the right button with a carrot / warped fungus on a stick is the boost (an item use);
    /// sneak gets off (1.8.9, 1.12.2, 26.x: the sneak reaches the server in the steer / input
    /// packet and the server takes the player off; 1.16.5: the client also gets off by itself
    /// a tick later). The vehicle's type and the player's seat are in the tracker
    /// ([`TickContext::entities`]: the entity's type, its `passengers()` list, index 0
    /// steers). ghast-ext wraps these as `Bot::mount`, `Bot::dismount`, `Bot::ride_jump` and
    /// `Bot::boost`.
    #[must_use]
    pub fn vehicle(&self) -> Option<crate::common::Vehicle> {
        self.world.vehicle()
    }

    /// Riding a vehicle ([`TickContext::vehicle`]).
    #[must_use]
    pub fn is_riding(&self) -> bool {
        self.world.vehicle().is_some()
    }

    /// Gliding with an elytra (1.12.2, 1.16.5, 26.x; shared flag 7: set by the client when a
    /// glide starts (on 1.12.2 by the server, after the client asked), cleared by the server on
    /// landing, in water or when the elytra breaks).
    #[must_use]
    pub fn is_gliding(&self) -> bool {
        self.world.gliding()
    }

    /// Starts gliding the way a player does (1.12.2, 1.16.5, 26.x): presses jump for this tick
    /// (the controls' `jump`, as [`TickContext::set_controls`] would; release it on the next
    /// tick). The client starts a glide on a fresh jump press in the air with an elytra
    /// equipped (not on the ground, not flying, not in water, not on a climbable): jump must
    /// have been released on the tick before (a held key is not a press). Nothing happens when
    /// those conditions do not hold. 1.12.2 only asks (`start_fall_flying`, while falling); the
    /// server starts the glide. On 1.12.2 / 1.16.5 the server's glide flag and the rockets it
    /// attaches are read from the first such press with an elytra on.
    pub fn start_gliding(&mut self) {
        self.core.controls.jump = true;
    }

    /// The version facts of an item stack (tool speeds, block item, food, usable), as the
    /// hands use them for the held stack. `None` for ids outside the item id range.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>) {
    /// if let Some(s) = ctx.inventory().hotbar(0) {
    ///     let food = ctx.item_facts(s).is_some_and(|f| f.food);
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn item_facts(&self, stack: &ghast_inventory::Stack) -> Option<hands::HeldItem> {
        let id = u16::try_from(stack.id()).ok()?;
        let count = u8::try_from(stack.count().clamp(0, 255)).unwrap_or(0);
        Some(crate::sim::held_item_facts(
            self.core.opts.caps.data,
            id,
            count,
            efficiency(stack),
        ))
    }

    /// Break progress per tick (vanilla `calcBlockBreakingData`) of the block at `pos` dug
    /// with `stack` (`None` = empty hand), with the factors the left button uses now: on
    /// ground, eyes in water, aqua affinity, haste / mining fatigue. The block breaks once the
    /// progress sums to 1, so it takes about `ceil(1 / speed)` ticks; 0 = unbreakable.
    /// Creative mode breaks every block at once and is not reflected here. `None` when the
    /// column is not loaded.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>, pos: ghast_client::BlockPos) {
    /// // The hotbar slot that digs `pos` fastest.
    /// let best = (0..9u8).max_by(|a, b| {
    ///     let s = |k: u8| ctx.dig_speed(pos, ctx.inventory().hotbar(k.into())).unwrap_or(0.0);
    ///     s(*a).total_cmp(&s(*b))
    /// });
    /// # }
    /// ```
    #[must_use]
    pub fn dig_speed(
        &self,
        pos: ghast_protocol::BlockPos,
        stack: Option<&ghast_inventory::Stack>,
    ) -> Option<f32> {
        let b = self.world.block_query(pos.x, pos.y, pos.z)?;
        if b.air {
            return Some(0.0);
        }
        let c = &*self.core;
        let eyes = self.eyes(&c.pose);
        let in_water = self
            .world
            .block_query(
                eyes.x.floor() as i32,
                eyes.y.floor() as i32,
                eyes.z.floor() as i32,
            )
            .is_some_and(|b| b.water);
        let held = stack.and_then(|s| self.item_facts(s));
        let factors = DigFactors {
            on_ground: c.pose.on_ground,
            in_water,
            aqua_affinity: c.aqua_affinity,
            haste: c.effects.get(&3).map_or(0, |a| (*a as u8).wrapping_add(1)),
            fatigue: c.effects.get(&4).map_or(0, |a| (*a as u8).wrapping_add(1)),
        };
        Some(hands::relative_hardness(&b, held.as_ref(), factors))
    }

    /// Starts digging `pos` on `face` (`block_dig` start, then an arm swing), breaking it at
    /// once when it is instant for the held item. Refused (nothing sent, `false`) unless the
    /// crosshair from the sent pose is on exactly that block face, and while the player is dead.
    pub fn dig(&mut self, pos: ghast_protocol::BlockPos, face: crate::common::Face) -> bool {
        if self.core.dead
            || !self
                .target()
                .is_some_and(|t| t.pos == pos && t.face == face)
        {
            return false;
        }
        let world = self.world;
        let blocks = |x: i32, y: i32, z: i32| world.block_query(x, y, z);
        let blocked = |p: ghast_protocol::BlockPos, f: crate::common::Face, id: u16| {
            world.place_suppressed(p, f, id)
        };
        let c = &mut *self.core;
        let mut placed = false;
        // right clicks on blocks: the version's oracle-proven rules (`Sim::place_rules`)
        let rules = ClickRules {
            sim: world,
            inv: &c.inv,
            sneaking: c.pose.sneaking,
            game_mode: c.game_mode,
            yaw: c.pose.yaw,
            pitch: c.pose.pitch,
            eyes: Vec3::new(0.0, 0.0, 0.0),
            food: use_food_level(c),
            creative: c.abilities.creative_mode(),
        };
        let mut io = HandsIo {
            blocks: &blocks,
            target: None,
            held: self.held,
            held_stack: c.inv.held().cloned(),
            inv_version: c.inv.version(),
            food: use_food_level(c),
            off_held: None,
            off_stack: None,
            entity: None,
            factors: DigFactors {
                on_ground: c.pose.on_ground,
                in_water: false,
                aqua_affinity: c.aqua_affinity,
                haste: c.effects.get(&3).map_or(0, |a| (*a as u8).wrapping_add(1)),
                fatigue: c.effects.get(&4).map_or(0, |a| (*a as u8).wrapping_add(1)),
            },
            sneaking: c.pose.sneaking,
            out: &mut c.out,
            broken: &mut c.broken_now,
            placed: &mut placed,
            spectator: c.game_mode == GameMode::Spectator,
            caps: c.opts.caps,
            creative: c.game_mode == GameMode::Creative,
            creative_dig: c.game_mode == GameMode::Creative && c.opts.caps.creative_instant_dig,
            place_blocked: &blocked,
            rules: &rules,
        };
        c.hands.click_block(pos, face, &mut io);
        c.out.push(attack_swing(c.opts.caps));
        true
    }

    /// Right-clicks `support`'s `face` at the absolute point `hit` (`block_place`, then an arm
    /// swing): places the held block or activates the block. Refused (nothing sent, `false`)
    /// while the player is dead (until the respawn the server would drop it without an answer,
    /// and vanilla's death screen takes the input), unless the crosshair from the sent pose is
    /// on exactly that block face, and on 1.8.9 /
    /// 1.12.2 when the vanilla client would write no packet because the held block cannot go
    /// there (the spot next to the face is not replaceable, or the block would overlap the
    /// player).
    pub fn place(
        &mut self,
        support: ghast_protocol::BlockPos,
        face: crate::common::Face,
        hit: Vec3,
    ) -> bool {
        if self.core.dead {
            return false;
        }
        let Some(t) = self.target().filter(|t| t.pos == support && t.face == face) else {
            return false;
        };
        let world = self.world;
        let Some(b) = world.block_query(support.x, support.y, support.z) else {
            return false;
        };
        let blocks = |x: i32, y: i32, z: i32| world.block_query(x, y, z);
        let blocked = |p: ghast_protocol::BlockPos, f: crate::common::Face, id: u16| {
            world.place_suppressed(p, f, id)
        };
        let c = &mut *self.core;
        let mut placed = false;
        let first = c.out.len();
        // right clicks on blocks: the version's oracle-proven rules (`Sim::place_rules`)
        let rules = ClickRules {
            sim: world,
            inv: &c.inv,
            sneaking: c.pose.sneaking,
            game_mode: c.game_mode,
            yaw: c.pose.yaw,
            pitch: c.pose.pitch,
            eyes: Vec3::new(0.0, 0.0, 0.0),
            food: use_food_level(c),
            creative: c.abilities.creative_mode(),
        };
        let mut io = HandsIo {
            blocks: &blocks,
            target: None,
            held: self.held,
            held_stack: c.inv.held().cloned(),
            inv_version: c.inv.version(),
            food: use_food_level(c),
            off_held: None,
            off_stack: None,
            entity: None,
            factors: DigFactors::default(),
            sneaking: c.pose.sneaking,
            out: &mut c.out,
            broken: &mut c.broken_now,
            placed: &mut placed,
            spectator: c.game_mode == GameMode::Spectator,
            caps: c.opts.caps,
            creative: c.game_mode == GameMode::Creative,
            creative_dig: c.game_mode == GameMode::Creative && c.opts.caps.creative_instant_dig,
            place_blocked: &blocked,
            rules: &rules,
        };
        c.hands
            .right_click_block(BlockHit { hit, ..t }, &b, &mut io);
        let _ = placed;
        if c.out.len() == first {
            // 1.8.9 / 1.12.2: the vanilla client would write no block packet (the block item
            // cannot go there): nothing is sent.
            return false;
        }
        predict_planting(c, world, first);
        if c.opts.caps.sends_swing {
            c.out.push(Outbound::Swing);
        }
        true
    }

    /// When the last inbound bytes arrived (a gap before a setback means lag).
    #[must_use]
    pub fn last_inbound(&self) -> Option<Instant> {
        self.core.last_inbound
    }

    /// The yaw / pitch this tick's movement step will use, from this tick's
    /// [`TickContext::set_aim`] and the digs / places written so far (incl. the turn held by
    /// [`crate::Client::hold_turn_on_action`]). Computed on a copy: the rotation's carried
    /// budget does not change. Clicks of held buttons, which run after the behaviour, are not
    /// seen. Without an aim this tick: the current look.
    #[must_use]
    pub fn planned_look(&self) -> (f32, f32) {
        let c = &*self.core;
        let now = (c.pose.yaw, c.pose.pitch);
        #[cfg(test)]
        if let Some(l) = c.forced_look {
            return l;
        }
        if !c.aimed {
            return now;
        }
        let mut r = c.rotation;
        let (yaw, pitch) = r.step(c.pose.yaw, c.pose.pitch);
        if c.opts.hold_turn_on_action && !post_look_ok(c, self.world, yaw, pitch) {
            now
        } else {
            (yaw, pitch)
        }
    }

    /// Starts or stops creative-style flight: the `abilities` packet goes out before this
    /// tick's movement step, like a double-tapped jump (but without the jump). Starting needs
    /// the server's "may fly" ability; asking for the current state sends nothing.
    pub fn set_flying(&mut self, flying: bool) {
        self.core.want_flying = Some(flying);
    }

    /// Turns held back so far because they would have taken the crosshair off a block dug or
    /// placed on the same tick (see [`crate::Client::hold_turn_on_action`]).
    #[must_use]
    pub fn held_turns(&self) -> u64 {
        self.core.held_turns
    }

    /// Behaviour status line (logged when it changes).
    pub fn status(&mut self, text: &str) {
        if self.core.status != text {
            text.clone_into(&mut self.core.status);
            log::info!(
                "[{}] t{} status: {text}",
                self.core.opts.name,
                self.core.tick
            );
        }
    }
}

/// Test helper: the clientbound packet id `$name` of a modern version (26.2 for any version
/// that is neither 26.1 nor 26.3).
#[cfg(test)]
#[allow(unused_macros)]
macro_rules! modern_cb_id {
    ($v:expr, $name:ident) => {
        match $v {
            crate::version::GameVersion::V26_1 => {
                ghast_protocol::v26_1::play::clientbound::id::$name
            }
            #[cfg(feature = "v26_3")]
            crate::version::GameVersion::V26_3 => {
                ghast_protocol::v26_3::play::clientbound::id::$name
            }
            _ => ghast_protocol::v26_2::play::clientbound::id::$name,
        }
    };
}

/// Test helper: a modern version's entity type id by name (as [`modern_cb_id`]).
#[cfg(test)]
#[allow(unused_macros)]
macro_rules! modern_entity_type {
    ($v:expr, $name:expr) => {
        match $v {
            crate::version::GameVersion::V26_1 => {
                ghast_data::v26_1::entity_by_name($name).unwrap().id
            }
            #[cfg(feature = "v26_3")]
            crate::version::GameVersion::V26_3 => {
                ghast_data::v26_3::entity_by_name($name).unwrap().id
            }
            _ => ghast_data::v26_2::entity_by_name($name).unwrap().id,
        }
    };
}

/// The engine replays of the modern versions' oracle goldens (`engine_modern_tests.rs`), compiled
/// once per version with that version's modules.
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_26_1.rs"]
mod tests_26_1;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "engine_tests_26_2.rs"]
mod tests_26_2;

/// The 26.3 engine replays (`engine_tests_26_3.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_3"
))]
#[path = "engine_tests_26_3.rs"]
mod tests_26_3;

/// Resource packs and the drop / swap actions on 1.8 – 1.16 (`engine_tests_actions.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_actions.rs"]
mod tests_actions;

/// Attacks' effect on the player, our flags byte, released keys (`engine_tests_combat.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "engine_tests_combat.rs"]
mod tests_combat;

/// The client view of other entities: drawn-box picks, entity events, clocks
/// (`engine_tests_entities.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "engine_tests_entities.rs"]
mod tests_entities;

/// The HUD and tab completion on every version (`engine_tests_hud.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "engine_tests_hud.rs"]
mod tests_hud;

/// The player's own effects, absorption, spawn point, hurts and death (`engine_tests_self.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "engine_tests_self.rs"]
mod tests_self;

/// Armor equips, item use events, click checks, resync signal, press preview
/// (`engine_tests_hands.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "engine_tests_hands.rs"]
mod tests_hands;

/// The legacy attack and item-use goldens through the engine (`engine_tests_combat_legacy.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_combat_legacy.rs"]
mod tests_combat_legacy;

/// The legacy creative mode actions through the engine (`engine_tests_creative.rs`).
#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "engine_tests_creative.rs"]
mod tests_creative;

/// The 1.8.9 piston goldens through the engine (`engine_tests_pistons_1_8.rs`).
#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "engine_tests_pistons_1_8.rs"]
mod tests_pistons_1_8;

/// Mount screen rules read off the tracked entity (`engine_tests_mounts.rs`).
#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "engine_tests_mounts.rs"]
mod tests_mounts;

/// The world's time on the legacy versions (`engine_tests_time.rs`).
#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "engine_tests_time.rs"]
mod tests_time;

/// The legacy special menus through the open-window path (`engine_tests_menus.rs`).
#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "engine_tests_menus.rs"]
mod tests_menus;

/// `Client::record` on every version (`engine_tests_record.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_record.rs"]
mod tests_record;

/// The engine replay of the 1.12.2 entity goldens (`engine_tests_1_12.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_1_12.rs"]
mod tests_1_12;

/// The engine replay of the 1.12.2 living mount goldens (`engine_tests_mounts_1_12.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_mounts_1_12.rs"]
mod tests_mounts_1_12;

/// The engine replay of the 1.8.9 boat goldens (`engine_tests_1_8.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_1_8.rs"]
mod tests_1_8;

/// The engine replay of the 1.8.9 living mount goldens (`engine_tests_mounts_1_8.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_mounts_1_8.rs"]
mod tests_mounts_1_8;

/// The engine replay of the 1.16.5 entity goldens (`engine_tests_1_16_5.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_1_16_5.rs"]
mod tests_1_16_5;

/// Block predictions and the server's answers (26.x acks, 1.16.5 dig answers).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "engine_tests_predict.rs"]
mod tests_predict;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
mod tests {
    use super::*;
    use crate::common::Teleport;
    use crate::common::{ChatPosition, EntityAction, JoinGame};
    use ghast_protocol::RawPacket;

    pub(super) fn opts(version: GameVersion) -> CoreOptions {
        CoreOptions {
            name: "test".into(),
            caps: version.caps(),
            settings: ClientSettings::default(),
            brand: Some("vanilla".into()),
            sensitivity: 0.5,
            silent_hold: Duration::from_millis(1500),
            hold_turn_on_action: true,
            accept_required_packs: true,
            entity_push: true,
            turn_rate: (
                crate::rotation::Rotation::MAX_YAW_PER_TICK,
                crate::rotation::Rotation::MAX_PITCH_PER_TICK,
            ),
            gui_releases_keys: true,
            inventory: match version.instance() {
                GameVersion::V1_8_9 => ghast_inventory::Version::V1_8,
                GameVersion::V1_12_2 => ghast_inventory::Version::V1_12,
                GameVersion::V26_1 => ghast_inventory::Version::V26_1,
                #[cfg(feature = "v26_2")]
                GameVersion::V26_2 => ghast_inventory::Version::V26_2,
                #[cfg(feature = "v26_3")]
                GameVersion::V26_3 => ghast_inventory::Version::V26_3,
                _ => ghast_inventory::Version::V1_16_5,
            },
        }
    }

    /// A 1.8.9 engine (physics) or a 1.16.5 one (stand-still mover).
    pub(super) fn engine(version: GameVersion) -> Engine<Box<dyn Sim>> {
        let sim: Box<dyn Sim> = match version.instance() {
            GameVersion::V1_8_9 => Box::new(crate::sim::Sim18::new()),
            GameVersion::V1_12_2 => Box::new(crate::sim::Sim12::new()),
            GameVersion::V26_1 => Box::new(crate::sim::Sim26::test_overworld()),
            #[cfg(feature = "v26_2")]
            GameVersion::V26_2 => Box::new(crate::sim::Sim262::test_overworld()),
            #[cfg(feature = "v26_3")]
            GameVersion::V26_3 => Box::new(crate::sim::Sim263::test_overworld()),
            _ => Box::new(crate::sim::Sim16::new()),
        };
        Engine::new(opts(version), sim)
    }

    /// Loads the column of chunk (x, z) the way the connection does.
    pub(super) fn load(e: &mut Engine<Box<dyn Sim>>, x: i32, z: i32) {
        let raw = match e.core.opts.caps.version.instance() {
            GameVersion::V1_8_9 => crate::sim::test_chunks::v1_8(x, z),
            GameVersion::V1_12_2 => crate::sim::test_chunks::v1_12_2(x, z),
            GameVersion::V26_1 => crate::sim::test_chunks::v26_1(x, z),
            #[cfg(feature = "v26_2")]
            GameVersion::V26_2 => crate::sim::test_chunks::v26_2(x, z),
            #[cfg(feature = "v26_3")]
            GameVersion::V26_3 => crate::sim::test_chunks::v26_3(x, z),
            _ => crate::sim::test_chunks::v1_16_5(x, z),
        };
        e.sim.world_packet(&raw).unwrap();
    }

    pub(super) fn join(e: &mut Engine<Box<dyn Sim>>) {
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 7,
            game_mode: GameMode::Survival,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        // The player's column and its neighbours (1.21.4+ loads the level only with all nine).
        for x in -1..=1 {
            for z in -1..=1 {
                load(e, x, z);
            }
        }
        e.handle(Inbound::Teleport(Teleport {
            x: 8.5,
            y: 64.0,
            z: 8.5,
            yaw: 90.0,
            pitch: 0.0,
            flags: 0,
            teleport_id: None,
            ..Default::default()
        }));
        // 1.21.4+: the server says the level's chunks are coming (game event 13).
        e.handle(Inbound::GameState {
            reason: 13,
            value: 0.0,
        });
        // The nine columns arrived before the previous tick: the level loads on the next one.
        e.core.near_loaded = 1;
        e.outbound().clear();
    }

    /// Records the tick's packets as names.
    pub(super) fn names(out: &mut Vec<Outbound>) -> Vec<&'static str> {
        let v = out
            .iter()
            .map(|o| match o {
                Outbound::Move(m) => m.trace_id(),
                Outbound::Chat(_) => "chat",
                Outbound::HeldSlot(_) => "held_slot",
                Outbound::Swing => "swing",
                Outbound::EntityAction { .. } | Outbound::RidingJump { .. } => "entity_action",
                Outbound::KeepAlive(_) => "keep_alive",
                Outbound::Transaction { .. } => "transaction",
                Outbound::TeleportConfirm(_) | Outbound::TeleportConfirmPose { .. } => {
                    "teleport_confirm"
                }
                Outbound::Punch => "punch",
                Outbound::Respawn => "respawn",
                Outbound::Settings(_) => "settings",
                Outbound::Brand(_) => "brand",
                Outbound::Abilities { .. } => "abilities",
                Outbound::Dig { .. } => "block_dig",
                Outbound::Place { .. }
                | Outbound::PlaceInside { .. }
                | Outbound::UseItem { .. } => "block_place",
                Outbound::SwingOffHand => "swing_off",
                Outbound::UseEntity { .. } => "use_entity",
                Outbound::Inventory(_) => "inventory",
                Outbound::PlayerInput(_) => "player_input",
                Outbound::TickEnd => "tick_end",
                Outbound::PlayerLoaded => "player_loaded",
                Outbound::ChatSessionUpdate => "chat_session_update",
                Outbound::ChunkBatchReceived(_) => "chunk_batch_received",
                Outbound::Pong(_) => "pong",
                Outbound::ResourcePackStatus { .. } => "resource_pack",
                Outbound::CookieResponse { .. } => "cookie_response",
                Outbound::LookAnswer { .. } => "C05",
                Outbound::VehicleMove { .. } => "vehicle_move",
                Outbound::SteerBoat { .. } => "steer_boat",
                Outbound::SteerVehicle { .. } => "steer_vehicle",
                Outbound::CustomClickAction { .. } => "custom_click_action",
                Outbound::DialogCommand(_) => "chat_command",
                Outbound::TabComplete { .. } => "tab_complete",
                Outbound::Raw(_) => "raw",
            })
            .collect();
        out.clear();
        v
    }

    pub(super) struct Script<F: FnMut(&mut TickContext<'_>)>(pub(super) F);
    impl<F: FnMut(&mut TickContext<'_>)> Behavior for Script<F> {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            (self.0)(ctx);
        }
    }

    #[test]
    fn join_sends_settings_then_brand() {
        let mut e = engine(GameVersion::V1_8_9);
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 1,
            game_mode: GameMode::Creative,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        assert_eq!(names(e.outbound()), ["settings", "brand"]);
    }

    #[test]
    fn nothing_before_the_first_teleport() {
        let mut e = engine(GameVersion::V1_8_9);
        let mut b = Idle;
        let t0 = Instant::now();
        load(&mut e, 0, 0);
        e.outbound().clear();
        for i in 0..5 {
            e.tick(&mut b, t0 + Duration::from_millis(50 * i));
        }
        assert!(e.outbound().is_empty());
    }

    #[test]
    fn teleport_reply_per_version() {
        let mut e = engine(GameVersion::V1_16_5);
        e.handle(Inbound::Teleport(Teleport {
            x: 1.0,
            y: 2.0,
            z: 3.0,
            yaw: 450.0,
            pitch: 100.0,
            flags: 0,
            teleport_id: Some(5),
            ..Default::default()
        }));
        let out = std::mem::take(e.outbound());
        assert_eq!(out[0], Outbound::TeleportConfirm(5));
        match out[1] {
            Outbound::Move(MovePacket::PositionLook {
                yaw,
                pitch,
                on_ground,
                ..
            }) => {
                assert_eq!((yaw, pitch, on_ground), (90.0, 90.0, false));
            }
            ref o => panic!("unexpected {o:?}"),
        }
        let mut e = engine(GameVersion::V1_8_9);
        e.handle(Inbound::Teleport(Teleport {
            x: 1.0,
            y: 2.0,
            z: 3.0,
            yaw: 450.0,
            pitch: 100.0,
            flags: 0,
            teleport_id: None,
            ..Default::default()
        }));
        let out = std::mem::take(e.outbound());
        assert_eq!(out.len(), 1);
        // 1.8 does not clamp the pitch.
        assert!(matches!(
            out[0],
            Outbound::Move(MovePacket::PositionLook {
                yaw: 90.0,
                pitch: 100.0,
                ..
            })
        ));
    }

    /// The crosshair is one pick (`ghast_physics::pick::v1_8::pick_target`, oracle-proven on
    /// `tests/golden/1.8.9/picks.jsonl.gz`) over the tracked entities: a zombie in front is the
    /// target and hides the block; one hit beyond 3 blocks but before the block leaves neither
    /// (vanilla's miss), so the block behind it is not dug either.
    #[test]
    fn entity_pick_uses_the_tracker_and_the_proven_pick() {
        use ghast_protocol::v1_8::play::clientbound::id;
        use std::cell::Cell;
        let raw = |id: i32, b: Vec<u8>| RawPacket {
            id,
            body: bytes::Bytes::from(b),
        };
        let zombie = |eid: u8, x: f64| {
            let mut b = vec![eid, 54];
            for v in [x, 64.0, 8.5] {
                b.extend(((v * 32.0) as i32).to_be_bytes());
            }
            b.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 0x7f]);
            raw(id::SPAWN_ENTITY_LIVING, b)
        };
        let mut e = engine(GameVersion::V1_8_9);
        let mut login = 7i32.to_be_bytes().to_vec();
        login.extend([0, 0, 2, 20, 7]);
        login.extend(b"default");
        login.push(0);
        e.sim.world_packet(&raw(id::LOGIN, login)).unwrap();
        e.sim.set_entities(Some(ghast_entity::Config::default()));
        join(&mut e);
        // Stone at (4, 65, 8): its east face is 3.5 blocks west of the eyes (8.5, 65.62, 8.5),
        // which look west (yaw 90).
        let pos: i64 = (4 << 38) | (65 << 26) | 8;
        let mut b = pos.to_be_bytes().to_vec();
        b.push(1 << 4);
        e.sim.world_packet(&raw(id::BLOCK_CHANGE, b)).unwrap();
        let t0 = Instant::now();
        e.note_inbound(t0);
        let seen = Cell::new((None, None));
        let look = |e: &mut Engine<Box<dyn Sim>>| {
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                seen.set((
                    ctx.target_entity().map(|h| (h.id, h.distance)),
                    ctx.target().map(|t| (t.pos, t.face)),
                ));
            });
            e.tick(&mut b, t0);
            seen.get()
        };
        assert_eq!(
            look(&mut e),
            (
                None,
                Some((ghast_protocol::BlockPos::new(4, 65, 8), crate::Face::East))
            )
        );
        // A zombie 2 blocks west: its box (0.6 wide) grown by the 1.8 margin 0.1 is hit at
        // x = 6.9, 1.6 away; the block behind is not the target.
        e.sim.world_packet(&zombie(50, 6.5)).unwrap();
        let (ent, block) = look(&mut e);
        let (eid, d) = ent.unwrap();
        assert_eq!(eid, 50);
        assert!((d - 1.6).abs() < 1e-6, "{d}");
        assert_eq!(block, None);
        // Gone, and one at x = 5.0 instead: hit at 5.4, 3.1 away (> 3) but before the block.
        e.sim
            .world_packet(&raw(id::ENTITY_DESTROY, vec![1, 50]))
            .unwrap();
        e.sim.world_packet(&zombie(51, 5.0)).unwrap();
        assert_eq!(look(&mut e), (None, None));
    }

    #[test]
    fn actions_precede_the_single_movement_packet() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            if ctx.tick() == 2 {
                ctx.select_slot(3);
                ctx.chat("hello");
                ctx.swing();
                ctx.set_controls(Controls {
                    sneak: true,
                    ..Controls::default()
                });
            }
        });
        e.tick(&mut b, t0);
        assert_eq!(names(e.outbound()), ["C06"]);
        e.tick(&mut b, t0);
        assert_eq!(
            names(e.outbound()),
            ["held_slot", "chat", "swing", "entity_action", "C03"]
        );
        for _ in 0..100 {
            e.tick(&mut b, t0);
            let n = names(e.outbound());
            assert_eq!(n.len(), 1, "one movement packet per tick: {n:?}");
        }
    }

    /// Raw packets go out in call order with the other actions, before the movement packet,
    /// and the wire writes them as given (the same frame as the typed packet).
    #[test]
    fn raw_packets_keep_the_call_order() {
        use crate::version::ClientVersion;
        for v in [GameVersion::V1_8_9, GameVersion::V26_1] {
            let mut e = engine(v);
            join(&mut e);
            let t0 = Instant::now();
            e.note_inbound(t0);
            let mut refused = None;
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                if ctx.tick() == 3 {
                    ctx.swing();
                    ctx.send_raw(0x7f, vec![1, 2, 3]);
                    ctx.send_packet(&ghast_protocol::v26_1::play::serverbound::ArmAnimation {
                        hand: ghast_protocol::v26_1::play::serverbound::ArmAnimationHand::OFF_HAND,
                    })
                    .unwrap();
                    refused = Some(ctx.send_packet(
                        &ghast_protocol::v26_1::play::clientbound::KeepAlive { keep_alive_id: 1 },
                    ));
                    ctx.chat("after");
                }
            });
            for _ in 0..2 {
                e.tick(&mut b, t0);
            }
            e.outbound().clear();
            e.tick(&mut b, t0);
            let out = e.outbound().clone();
            let n = names(e.outbound());
            assert_eq!(n[..4], ["swing", "raw", "raw", "chat"], "{v:?} {n:?}");
            let movement = n.iter().position(|x| {
                x.starts_with('C') || x.contains("position") || *x == "flying" || *x == "look"
            });
            assert!(movement.is_none_or(|m| m > 3), "{v:?} {n:?}");
            assert!(refused.unwrap().is_err());
            // The wire writes the raw packet as the typed one.
            let typed = ghast_protocol::v26_1::play::serverbound::ArmAnimation {
                hand: ghast_protocol::v26_1::play::serverbound::ArmAnimationHand::OFF_HAND,
            };
            let mut want = ghast_protocol::FrameEncoder::new();
            want.write_packet(&typed).unwrap();
            let mut got = ghast_protocol::FrameEncoder::new();
            let mut wire = crate::version::Wire26_1::default();
            crate::version::V26_1::write_play(&mut got, &out[2], &mut wire).unwrap();
            assert_eq!(got.take(), want.take());
        }
    }

    #[test]
    fn standing_bot_packets() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let mut b = Idle;
        let t0 = Instant::now();
        e.note_inbound(t0);
        // First tick: the position differs from the fresh player's lastReported (origin).
        e.tick(&mut b, t0);
        let out = std::mem::take(e.outbound());
        assert!(matches!(
            out[..],
            [Outbound::Move(MovePacket::PositionLook {
                on_ground: false,
                ..
            })]
        ));
        // Then flying (on ground) with a position refresh every 21st tick.
        let mut kinds = Vec::new();
        for _ in 0..42 {
            e.tick(&mut b, t0);
            kinds.extend(names(e.outbound()));
        }
        assert_eq!(kinds.iter().filter(|k| **k == "C04").count(), 2);
        assert_eq!(kinds.iter().filter(|k| **k == "C03").count(), 40);
        assert_eq!((kinds[20], kinds[41]), ("C04", "C04"));
        assert!(e.core.sent.on_ground);
    }

    #[test]
    fn silent_server_freezes_behaviour() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut ticks = 0;
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ticks += 1;
            ctx.set_controls(Controls {
                sneak: true,
                ..Controls::default()
            });
        });
        e.tick(&mut b, t0 + Duration::from_millis(100));
        e.tick(&mut b, t0 + Duration::from_millis(1600));
        // Frozen: keys released, so the sneak stops; still one movement packet.
        let n = names(e.outbound());
        assert_eq!(n, ["entity_action", "C06", "entity_action", "C03"]);
        e.note_inbound(t0 + Duration::from_millis(1700));
        e.tick(&mut b, t0 + Duration::from_millis(1700));
        let _ = b;
        assert_eq!(ticks, 2);
    }

    #[test]
    fn keepalive_answered_transactions_left_to_the_inventory() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        e.handle(Inbound::KeepAlive(42));
        // The engine never answers confirms: the inventory does (exactly once), see the
        // fake-server test.
        e.handle(Inbound::Transaction {
            window_id: 0,
            action: -5,
            accepted: false,
        });
        assert_eq!(std::mem::take(e.outbound()), [Outbound::KeepAlive(42)]);
    }

    #[test]
    fn panicking_behaviour_does_not_stop_the_tick() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            if ctx.tick() == 2 {
                panic!("boom");
            }
        });
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        for _ in 0..5 {
            e.tick(&mut b, t0);
        }
        std::panic::set_hook(hook);
        assert!(e.state.failed);
        assert_eq!(names(e.outbound()).len(), 5);
    }

    #[test]
    fn chat_events_reach_the_behaviour_once() {
        let mut e = engine(GameVersion::V1_16_5);
        join(&mut e);
        e.handle(Inbound::Chat(ChatMessage {
            rendered: None,
            json: r#"{"text":"hi"}"#.into(),
            position: ChatPosition::System,
            sender: None,
        }));
        let mut seen = Vec::new();
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            seen.extend(ctx.events().chat.iter().map(ChatMessage::plain));
        });
        let t0 = Instant::now();
        e.tick(&mut b, t0);
        e.tick(&mut b, t0);
        let _ = b;
        assert_eq!(seen, ["hi"]);
    }

    /// Joining already dead (health 0, no death event): with the immediate-respawn rule the
    /// tick asks to respawn (vanilla's screen check) until the respawn arrives; with the
    /// death screen nothing is sent, the behaviour sees `died` and may call `respawn`.
    #[test]
    fn joining_dead_respawns_like_vanilla() {
        let mut versions = vec![
            (GameVersion::V1_8_9, false),
            (GameVersion::V1_12_2, false),
            (GameVersion::V1_16_5, true),
            (GameVersion::V26_1, true),
        ];
        #[cfg(feature = "v26_2")]
        versions.push((GameVersion::V26_2, true));
        #[cfg(feature = "v26_3")]
        versions.push((GameVersion::V26_3, true));
        for (v, rule) in versions {
            for immediate in [false, true] {
                let mut e = engine(v);
                join(&mut e);
                if rule {
                    e.handle(Inbound::GameState {
                        reason: 11,
                        value: if immediate { 1.0 } else { 0.0 },
                    });
                }
                e.handle(Inbound::Health(crate::common::Health {
                    health: 0.0,
                    food: 20,
                    saturation: 5.0,
                    ..crate::common::Health::default()
                }));
                let t0 = Instant::now();
                e.note_inbound(t0);
                let mut died = false;
                let mut b = Script(|ctx: &mut TickContext<'_>| died |= ctx.events().died);
                let mut respawns = 0;
                for _ in 0..3 {
                    e.tick(&mut b, t0);
                    respawns += e
                        .outbound()
                        .iter()
                        .filter(|o| matches!(o, Outbound::Respawn))
                        .count();
                    e.outbound().clear();
                }
                let _ = b;
                assert!(died, "{v:?}");
                let want = if rule && immediate { 3 } else { 0 };
                assert_eq!(respawns, want, "{v:?} immediate {immediate}");
            }
        }
    }

    #[test]
    fn immediate_respawn_1_16() {
        let mut e = engine(GameVersion::V1_16_5);
        join(&mut e);
        e.handle(Inbound::GameState {
            reason: 11,
            value: 1.0,
        });
        e.handle(Inbound::Died { entity_id: 7 });
        assert_eq!(e.outbound().as_slice(), [Outbound::Respawn]);
    }

    /// Left button on the floor: START, swings, FINISH, all before the tick's movement
    /// packet; the broken block is predicted air and the player falls into the hole.
    #[test]
    fn dig_with_the_left_button() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_aim(90.0, 89.5);
            let down = ctx.target().is_some_and(|t| {
                t.pos == ghast_protocol::BlockPos::new(8, 63, 8) && t.face == crate::Face::Up
            });
            ctx.set_buttons(Buttons {
                left: down,
                right: false,
            });
        });
        let mut ticks = Vec::new();
        for _ in 0..200 {
            e.tick(&mut b, t0);
            let n = names(e.outbound());
            assert_eq!(n.iter().filter(|x| x.starts_with('C')).count(), 1, "{n:?}");
            assert!(n.last().unwrap().starts_with('C'), "movement last: {n:?}");
            ticks.push(n);
        }
        let flat: Vec<&str> = ticks.iter().flatten().copied().collect();
        assert_eq!(
            flat.iter().filter(|x| **x == "block_dig").count(),
            2,
            "start + finish"
        );
        assert!(e.core.hands.broken == 1);
        // Stone by hand: not harvestable, 1 / 1.5 / 100 per tick -> 151 damage ticks.
        let start = ticks.iter().position(|t| t.contains(&"block_dig")).unwrap();
        let finish = ticks
            .iter()
            .rposition(|t| t.contains(&"block_dig"))
            .unwrap();
        assert_eq!(finish - start, 150);
        assert!(e.sim.block_query(8, 63, 8).unwrap().air);
        assert!(
            e.core.pose.pos.y < 64.0,
            "falls into the hole: {:?}",
            e.core.pose.pos
        );
    }

    /// `TickView::outbound` lists the tick's packets (the left button's dig start among them,
    /// ahead of the movement packet); `prediction_sequence` is what the wire reports, and the
    /// modern wire counts the predicting packets.
    #[test]
    fn outbound_visible_to_the_behaviour() {
        use crate::version::ClientVersion;
        struct Watch {
            seen: Vec<Vec<Outbound>>,
            seq: Vec<Option<i32>>,
        }
        impl Behavior for Watch {
            fn tick(&mut self, ctx: &mut TickContext<'_>) {
                self.seq.push(ctx.prediction_sequence());
                ctx.set_aim(90.0, 89.5);
                let down = ctx.target().is_some_and(|t| t.face == crate::Face::Up);
                ctx.set_buttons(Buttons {
                    left: down,
                    right: false,
                });
            }
            fn after_tick(&mut self, view: &TickView<'_>) {
                self.seen.push(view.outbound().to_vec());
                assert_eq!(view.prediction_sequence(), *self.seq.last().unwrap());
            }
        }
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut b = Watch {
            seen: Vec::new(),
            seq: Vec::new(),
        };
        for t in 0..20 {
            e.note_sequence(Some(t));
            e.tick(&mut b, t0);
            assert_eq!(*e.outbound(), *b.seen.last().unwrap());
            e.outbound().clear();
        }
        assert_eq!(b.seq.last(), Some(&Some(19)));
        let dig = b
            .seen
            .iter()
            .find(|o| o.iter().any(|p| matches!(p, Outbound::Dig { .. })))
            .expect("a dig start");
        assert!(matches!(
            dig.iter()
                .find(|p| matches!(p, Outbound::Dig { .. }))
                .unwrap(),
            Outbound::Dig {
                status: crate::common::DigStatus::Start,
                face: crate::Face::Up,
                ..
            }
        ));
        assert!(matches!(dig.last(), Some(Outbound::Move(_))));
        // 26.1's wire: start and finish take a new number, abort does not.
        let mut wire = crate::version::Wire26_1::default();
        let mut enc = ghast_protocol::FrameEncoder::new();
        let dig = |status| Outbound::Dig {
            status,
            pos: ghast_protocol::BlockPos::new(1, 2, 3),
            face: crate::Face::Up,
        };
        use crate::common::DigStatus;
        assert_eq!(crate::version::V26_1::prediction_sequence(&wire), Some(0));
        for (s, want) in [
            (DigStatus::Start, 1),
            (DigStatus::Abort, 1),
            (DigStatus::Start, 2),
            (DigStatus::Finish, 3),
        ] {
            crate::version::V26_1::write_play(&mut enc, &dig(s), &mut wire).unwrap();
            assert_eq!(
                crate::version::V26_1::prediction_sequence(&wire),
                Some(want)
            );
        }
        assert_eq!(crate::version::V1_8::prediction_sequence(&()), None);
    }

    /// `dig_speed` is the left button's per-tick progress; `item_facts` the hands' facts.
    #[test]
    fn dig_speed_and_item_facts() {
        // 1.16.5 facts by name (its test chunk is empty).
        let mut e = engine(GameVersion::V1_16_5);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            let id = |n: &str| i32::from(ghast_data::v1_16_5::Item::from_name(n).unwrap().id());
            let bread = ctx.item_facts(&ghast_inventory::Stack::new(id("bread"), 3, 0));
            assert!(bread.is_some_and(|f| f.food && f.usable && !f.places_block && f.count == 3));
            let dirt = ctx.item_facts(&ghast_inventory::Stack::new(id("dirt"), 1, 0));
            assert!(dirt.is_some_and(|f| f.places_block && !f.food));
        });
        e.tick(&mut b, t0);

        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        e.note_inbound(t0);
        let got = std::cell::Cell::new(None);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            let stone = ghast_protocol::BlockPos::new(8, 63, 8);
            let pick = ghast_inventory::Stack::new(278, 1, 0);
            let facts = ctx.item_facts(&pick).unwrap();
            assert!(!facts.places_block && !facts.food);
            got.set(Some((
                ctx.dig_speed(stone, None),
                ctx.dig_speed(stone, Some(&pick)),
                ctx.dig_speed(ghast_protocol::BlockPos::new(8, 64, 8), None),
                ctx.dig_speed(ghast_protocol::BlockPos::new(500, 63, 8), None),
            )));
        });
        // Land first (in the air the progress is ÷5).
        for _ in 0..40 {
            e.tick(&mut b, t0);
        }
        assert!(e.core.pose.on_ground, "{:?}", e.core.pose);
        let (hand, pick, air, unloaded) = got.get().expect("ticked");
        // Stone by hand: not harvestable, 1 / 1.5 / 100 per tick (the 150 ticks of
        // `dig_with_the_left_button`).
        assert_eq!(hand, Some(1.0 / 1.5 / 100.0));
        // Diamond pickaxe: speed 8, harvestable: 8 / 1.5 / 30.
        assert_eq!(pick, Some(8.0 / 1.5 / 30.0));
        assert_eq!(air, Some(0.0));
        assert_eq!(unloaded, None);
    }

    /// `place` is refused unless the sent look is on the face; then C08 + C0A before the
    /// movement packet.
    #[test]
    fn place_needs_the_sent_look() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let floor = ghast_protocol::BlockPos::new(8, 63, 8);
        let mut results = Vec::new();
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_aim(90.0, 89.5);
            results.push(ctx.place(floor, crate::Face::Up, Vec3::new(8.5, 64.0, 8.5)));
        });
        // Torches in the selected hotbar slot (window 0 slot 36): a full block would go into
        // the player's own box, which the 1.8 client does not even send.
        e.core
            .inv
            .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(50, 64, 0)));
        let mut placed_tick = None;
        for i in 0..20 {
            e.tick(&mut b, t0);
            let n = names(e.outbound());
            if n.contains(&"block_place") {
                assert_eq!(n[..2], ["block_place", "swing"], "{n:?}");
                placed_tick.get_or_insert(i);
            }
        }
        let _ = b;
        let first = results.iter().position(|r| *r).unwrap();
        assert!(first > 3, "refused while still turning");
        assert_eq!(placed_tick, Some(first));
        assert_eq!(e.core.inv.held().map(|s| s.id()), Some(50));
    }

    #[test]
    fn sneak_action_order() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_controls(Controls {
                sneak: true,
                ..Controls::default()
            });
        });
        e.tick(&mut b, Instant::now());
        let out = std::mem::take(e.outbound());
        assert_eq!(
            out[0],
            Outbound::EntityAction {
                entity_id: 7,
                action: EntityAction::StartSneaking
            }
        );
        assert!(matches!(out[1], Outbound::Move(_)));
    }

    /// Block changes reach the behaviour once, in arrival order, only when asked for.
    #[test]
    fn block_updates_per_version() {
        use ghast_protocol::BlockPos;
        for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
            let mut e = engine(v);
            join(&mut e);
            e.sim.collect_block_updates(true);
            let t0 = Instant::now();
            e.note_inbound(t0);
            let raws = match v.instance() {
                GameVersion::V1_8_9 => {
                    use ghast_protocol::v1_8::play::clientbound as cb;
                    vec![
                        RawPacket::from_packet(&cb::BlockChange {
                            location: BlockPos::new(3, 63, 4),
                            r#type: 59 << 4 | 7,
                        })
                        .unwrap(),
                        RawPacket::from_packet(&cb::MultiBlockChange {
                            chunk_x: 0,
                            chunk_z: 0,
                            records: vec![cb::MultiBlockChangeRecords {
                                horizontal_pos: 5 << 4 | 6,
                                y: 62,
                                block_id: 60 << 4 | 7,
                            }],
                        })
                        .unwrap(),
                    ]
                }
                GameVersion::V1_12_2 => {
                    use ghast_protocol::v1_12_2::play::clientbound as cb;
                    vec![
                        RawPacket::from_packet(&cb::BlockChange {
                            location: BlockPos::new(3, 63, 4),
                            r#type: 59 << 4 | 7,
                        })
                        .unwrap(),
                        RawPacket::from_packet(&cb::MultiBlockChange {
                            chunk_x: 0,
                            chunk_z: 0,
                            records: vec![cb::MultiBlockChangeRecords {
                                horizontal_pos: 5 << 4 | 6,
                                y: 62,
                                block_id: 60 << 4 | 7,
                            }],
                        })
                        .unwrap(),
                    ]
                }
                GameVersion::V26_1 => {
                    use ghast_protocol::v26_1::play::clientbound as cb;
                    // Section y = -1 (20-bit two's complement), local x 5 z 6 y 14.
                    let local = (5 << 8 | 6 << 4 | 14) as i64;
                    vec![
                        RawPacket::from_packet(&cb::BlockChange {
                            location: BlockPos::new(3, 63, 4),
                            r#type: 1,
                        })
                        .unwrap(),
                        RawPacket::from_packet(&cb::MultiBlockChange {
                            chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                                x: 0,
                                z: 0,
                                y: -1,
                            },
                            records: vec![9 << 12 | local],
                        })
                        .unwrap(),
                    ]
                }
                #[cfg(feature = "v26_2")]
                GameVersion::V26_2 => {
                    use ghast_protocol::v26_2::play::clientbound as cb;
                    // Section y = -1 (20-bit two's complement), local x 5 z 6 y 14.
                    let local = (5 << 8 | 6 << 4 | 14) as i64;
                    vec![
                        RawPacket::from_packet(&cb::BlockChange {
                            location: BlockPos::new(3, 63, 4),
                            r#type: 1,
                        })
                        .unwrap(),
                        RawPacket::from_packet(&cb::MultiBlockChange {
                            chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                                x: 0,
                                z: 0,
                                y: -1,
                            },
                            records: vec![9 << 12 | local],
                        })
                        .unwrap(),
                    ]
                }
                #[cfg(feature = "v26_3")]
                GameVersion::V26_3 => {
                    use ghast_protocol::v26_3::play::clientbound as cb;
                    // Section y = -1 (20-bit two's complement), local x 5 z 6 y 14.
                    let local = (5 << 8 | 6 << 4 | 14) as i64;
                    vec![
                        RawPacket::from_packet(&cb::BlockChange {
                            location: BlockPos::new(3, 63, 4),
                            r#type: 1,
                        })
                        .unwrap(),
                        RawPacket::from_packet(&cb::MultiBlockChange {
                            chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                                x: 0,
                                z: 0,
                                y: -1,
                            },
                            records: vec![9 << 12 | local],
                        })
                        .unwrap(),
                    ]
                }
                _ => {
                    use ghast_protocol::v1_16_5::play::clientbound as cb;
                    // Section y = -1 (20-bit two's complement), local x 5 z 6 y 14.
                    let local = (5 << 8 | 6 << 4 | 14) as i64;
                    vec![
                        RawPacket::from_packet(&cb::BlockChange {
                            location: BlockPos::new(3, 63, 4),
                            r#type: 1,
                        })
                        .unwrap(),
                        RawPacket::from_packet(&cb::MultiBlockChange {
                            chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                                x: 0,
                                z: 0,
                                y: 0xF_FFFF,
                            },
                            not_trust_edges: false,
                            records: vec![9 << 12 | local],
                        })
                        .unwrap(),
                    ]
                }
            };
            for raw in &raws {
                e.sim.world_packet(raw).unwrap();
            }
            let mut seen = Vec::new();
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                seen.push(ctx.events().block_updates.clone());
            });
            e.tick(&mut b, t0);
            e.tick(&mut b, t0);
            let _ = b;
            let want = match v.instance() {
                GameVersion::V1_8_9 | GameVersion::V1_12_2 => vec![
                    (BlockPos::new(3, 63, 4), 59 << 4 | 7),
                    (BlockPos::new(5, 62, 6), 60 << 4 | 7),
                ],
                _ => vec![(BlockPos::new(3, 63, 4), 1), (BlockPos::new(5, -2, 6), 9)],
            };
            assert_eq!(seen, [want, Vec::new()], "{v:?}");

            // Not collected when not asked for.
            e.sim.collect_block_updates(false);
            e.sim.world_packet(&raws[0]).unwrap();
            let mut n = usize::MAX;
            let mut b = Script(|ctx: &mut TickContext<'_>| n = ctx.events().block_updates.len());
            e.tick(&mut b, t0);
            let _ = b;
            assert_eq!(n, 0);
        }
    }

    /// `set_flying` sends the abilities packet before the move, only when allowed and changed.
    #[test]
    fn set_flying_needs_may_fly() {
        for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
            let mut e = engine(v);
            join(&mut e);
            let t0 = Instant::now();
            e.note_inbound(t0);
            // In the air (flight ends on landing, like vanilla).
            e.handle(Inbound::Teleport(Teleport {
                x: 8.5,
                y: 70.0,
                z: 8.5,
                yaw: 90.0,
                pitch: 0.0,
                flags: 0,
                teleport_id: Some(2),
                ..Default::default()
            }));
            e.outbound().clear();
            let mut b = Script(|ctx: &mut TickContext<'_>| ctx.set_flying(true));
            e.tick(&mut b, t0);
            assert!(!names(e.outbound()).contains(&"abilities"), "{v:?}");
            assert!(!e.core.pose.flying);
            e.handle(Inbound::Abilities(Abilities {
                flags: 4,
                ..Abilities::default()
            }));
            e.tick(&mut b, t0);
            let out = std::mem::take(e.outbound());
            assert_eq!(
                out[0],
                Outbound::Abilities {
                    flags: 6,
                    flying_speed: 0.05,
                    walking_speed: 0.1
                },
                "{v:?}"
            );
            assert!(matches!(out[1], Outbound::Move(_)), "{out:?}");
            assert!(e.core.pose.flying && e.core.sent.flying);
            // Already flying: nothing more.
            e.tick(&mut b, t0);
            assert!(!names(e.outbound()).contains(&"abilities"));
            let _ = b;
        }
    }

    /// 1.12.2 runs the vanilla-exact physics: the player is added to its chunk on the first
    /// tick (nothing sent), then walks on the stone floor and sends its moves; standing still
    /// sends no idle on-ground packets (1.9+).
    #[test]
    fn v1_12_2_walks_with_physics() {
        let mut e = engine(GameVersion::V1_12_2);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut idle = Script(|_: &mut TickContext<'_>| {});
        e.tick(&mut idle, t0);
        assert!(
            !names(e.outbound())
                .iter()
                .any(|n| matches!(*n, "C04" | "C06"))
        );
        for _ in 0..5 {
            e.tick(&mut idle, t0);
        }
        e.outbound().clear();
        let start = e.core.pose.pos;
        assert!(e.core.pose.on_ground, "{:?}", e.core.pose);
        let mut walk = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_controls(crate::common::Controls {
                forward: true,
                ..Default::default()
            });
        });
        for _ in 0..10 {
            e.tick(&mut walk, t0);
        }
        let _ = walk;
        let moved = names(e.outbound());
        assert!(
            moved.iter().any(|n| matches!(*n, "C04" | "C06")),
            "{moved:?}"
        );
        // Yaw 90 faces -X.
        assert!(e.core.pose.pos.x < start.x - 0.5, "{:?}", e.core.pose.pos);
        assert_eq!(e.core.pose.pos.y, 64.0);
        let mut stop = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_controls(crate::common::Controls::default());
        });
        for _ in 0..30 {
            e.tick(&mut stop, t0);
        }
        e.outbound().clear();
        for _ in 0..5 {
            e.tick(&mut stop, t0);
        }
        let _ = (idle, stop);
        // No idle on-ground packets; at most the position refresh every 20 ticks.
        let still = names(e.outbound());
        assert!(still.len() <= 1 && !still.contains(&"C03"), "{still:?}");
    }

    /// A behaviour that reports `running() == false` is not ticked again.
    #[test]
    fn finished_behaviour_is_not_ticked() {
        struct Three(std::rc::Rc<std::cell::Cell<u32>>);
        impl Behavior for Three {
            fn tick(&mut self, _ctx: &mut TickContext<'_>) {
                self.0.set(self.0.get() + 1);
            }
            fn running(&self) -> bool {
                self.0.get() < 3
            }
        }
        let ticks = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut b: Box<dyn Behavior> = Box::new(Three(ticks.clone()));
        for _ in 0..10 {
            e.tick(&mut b, t0);
            // The player keeps sending its movement packet.
            let out = std::mem::take(e.outbound());
            assert!(
                out.iter().any(|o| matches!(o, Outbound::Move(_))),
                "{out:?}"
            );
        }
        assert_eq!(
            ticks.get(),
            3,
            "not ticked after running() == false (through the Box)"
        );
    }

    /// A turn that would take the crosshair off a block placed this tick waits one tick.
    #[test]
    fn turn_held_on_a_place_tick() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        e.core
            .inv
            .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(50, 64, 0)));
        let floor = ghast_protocol::BlockPos::new(8, 63, 8);
        let mut tick = 0;
        let mut placed_at = None;
        let mut pitches = Vec::new();
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            tick += 1;
            if placed_at.is_none() {
                ctx.set_aim(90.0, 89.5);
                if ctx.place(floor, crate::Face::Up, Vec3::new(8.5, 64.0, 8.5)) {
                    placed_at = Some(tick);
                    // Look up on the same tick: held back.
                    ctx.set_aim(90.0, -60.0);
                }
            } else {
                ctx.set_aim(90.0, -60.0);
            }
            pitches.push(ctx.pose().pitch);
        });
        for _ in 0..30 {
            e.tick(&mut b, t0);
            e.outbound().clear();
        }
        let _ = b;
        let p = placed_at.expect("placed");
        assert_eq!(e.core.held_turns, 1);
        // Pose at the start of the tick after the place: still the place look.
        assert_eq!(pitches[p], pitches[p - 1], "{pitches:?}");
        assert!(pitches[p + 1] < pitches[p], "{pitches:?}");
    }

    /// `click` returns the ticket its confirm carries.
    #[test]
    fn click_ticket_matches_the_confirm() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        e.core
            .inv
            .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(50, 64, 0)));
        let mut ticket = None;
        let mut n = 0;
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            n += 1;
            if n == 1 {
                ctx.open_inventory().unwrap();
            } else if ticket.is_none() {
                ticket = ctx
                    .click(ghast_inventory::Click::Pickup {
                        slot: 36,
                        right: false,
                    })
                    .ok();
            }
        });
        for _ in 0..3 {
            e.tick(&mut b, t0);
        }
        let _ = b;
        let t = ticket.expect("click sent");
        assert_eq!(t.window_id, 0);
        assert!(t.matches(&ghast_inventory::ClickResult::new(
            0,
            t.action,
            ghast_inventory::ClickOutcome::Accepted,
        )));
    }

    /// 1.8 planting uses the seed at once (vanilla `SeedItem.use` on the client), seeds on
    /// stone keep the stack; a torch on stone goes on at once too (the 1.8.9 right-click
    /// rules, `ghast_data::v1_8::place`).
    #[test]
    fn planting_uses_the_seed_at_once() {
        use ghast_protocol::v1_8::play::clientbound as cb;
        for (soil, item, used) in [
            (60 << 4 | 7, 295, true),
            (1 << 4, 295, false),
            (1 << 4, 50, true),
        ] {
            let mut e = engine(GameVersion::V1_8_9);
            join(&mut e);
            let t0 = Instant::now();
            e.note_inbound(t0);
            let floor = ghast_protocol::BlockPos::new(8, 63, 8);
            let raw = RawPacket::from_packet(&cb::BlockChange {
                location: floor,
                r#type: soil,
            })
            .unwrap();
            e.sim.world_packet(&raw).unwrap();
            e.core
                .inv
                .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(item, 64, 0)));
            let mut done = false;
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                ctx.set_aim(90.0, 89.5);
                if !done {
                    done = ctx.place(floor, crate::Face::Up, Vec3::new(8.5, 64.0, 8.5));
                }
            });
            let mut sent = None;
            for _ in 0..20 {
                e.tick(&mut b, t0);
                for o in e.outbound().drain(..) {
                    if let Outbound::Place { held, .. } = o {
                        sent = held.map(|h| h.count());
                    }
                }
            }
            let _ = b;
            assert_eq!(sent, Some(64), "the packet carries the stack before use");
            let left = e.core.inv.held().map(|s| s.count());
            assert_eq!(
                left,
                Some(if used { 63 } else { 64 }),
                "soil {soil} item {item}"
            );
        }
    }

    /// `planned_look` is the look the movement step then uses: a plain turn, a turn held on a
    /// place tick, no aim; and it leaves the rotation's budget alone.
    #[test]
    fn planned_look_is_the_next_look() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        e.core
            .inv
            .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(50, 64, 0)));
        let floor = ghast_protocol::BlockPos::new(8, 63, 8);
        let mut n = 0;
        let mut placed = false;
        let mut plans: Vec<(f32, f32)> = Vec::new();
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            n += 1;
            if n % 5 == 0 {
                // No aim this tick: the current look.
            } else if !placed {
                ctx.set_aim(90.0, 89.5);
                if ctx.place(floor, crate::Face::Up, Vec3::new(8.5, 64.0, 8.5)) {
                    placed = true;
                    ctx.set_aim(90.0, -60.0);
                }
            } else {
                ctx.set_aim(150.0, -60.0);
            }
            // Asking twice changes nothing.
            let p = ctx.planned_look();
            assert_eq!(p, ctx.planned_look());
            plans.push(p);
        });
        let mut looks = Vec::new();
        for _ in 0..40 {
            e.tick(&mut b, t0);
            e.outbound().clear();
            looks.push((e.core.pose.yaw, e.core.pose.pitch));
        }
        let _ = b;
        assert!(placed);
        assert_eq!(e.core.test_held_turns(), 1);
        assert_eq!(plans, looks);
    }

    /// A teleport event keeps the sent pose from before the overwrite, the raw values and the
    /// resolved pose.
    #[test]
    fn teleport_event_has_the_sent_pose_before() {
        for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
            let mut e = engine(v);
            join(&mut e);
            let t0 = Instant::now();
            e.note_inbound(t0);
            let mut seen = Vec::new();
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                seen.extend(ctx.events().teleports.iter().copied());
            });
            e.tick(&mut b, t0);
            let sent = e.core.sent;
            // Relative yaw +30, absolute position.
            let tp = Teleport {
                x: 10.5,
                y: 64.0,
                z: 8.5,
                yaw: 30.0,
                pitch: 0.0,
                flags: crate::common::teleport_flags::YAW,
                teleport_id: Some(9),
                relative: crate::common::teleport_flags::YAW as u32,
                ..Default::default()
            };
            e.handle(Inbound::Teleport(tp));
            e.tick(&mut b, t0);
            e.tick(&mut b, t0);
            let _ = b;
            // The spawn position first (join), then ours, each once.
            assert_eq!(seen.len(), 2, "{v:?}");
            let ev = seen[1];
            assert_eq!(ev.teleport, tp);
            assert_eq!(ev.sent_before, sent);
            assert_eq!(ev.after.pos, Vec3::new(10.5, 64.0, 8.5));
            assert_eq!(ev.after.yaw, sent.yaw + 30.0, "{v:?}");
        }
    }

    /// A container the server opened and the behaviour closed (`close_window`) no longer
    /// holds the mouse: the left button digs again (both versions). While it is open the
    /// buttons are up.
    #[test]
    fn closed_window_frees_the_buttons() {
        for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
            let mut e = engine(v);
            join(&mut e);
            let t0 = Instant::now();
            e.note_inbound(t0);
            if v.instance() == GameVersion::V1_16_5 {
                // The 1.16 test chunk is all air: put a stone floor under the player.
                use ghast_protocol::v1_16_5::play::clientbound as cb;
                let raw = RawPacket::from_packet(&cb::BlockChange {
                    location: ghast_protocol::BlockPos::new(8, 63, 8),
                    r#type: 1,
                })
                .unwrap();
                e.sim.world_packet(&raw).unwrap();
            }
            e.core.inv.on_open_window(
                5,
                Some(ghast_inventory::WindowKind::Chest { rows: 3 }),
                "Vault".into(),
            );
            e.handle(Inbound::OpenWindow(5));
            // Something on the cursor: vanilla's client-side close drops it (the server
            // throws it out), so the client forgets it too.
            e.core
                .inv
                .on_set_slot(-1, -1, Some(ghast_inventory::Stack::new(1, 3, 0)));
            let mut n = 0;
            let mut closed_at = None;
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                n += 1;
                ctx.set_aim(90.0, 89.5);
                ctx.set_buttons(Buttons {
                    left: true,
                    right: false,
                });
                if n == 15 {
                    assert!(ctx.inventory().cursor().is_some());
                    ctx.close_window().unwrap();
                    assert_eq!(ctx.open_window(), None);
                    let inv = ctx.inventory();
                    assert!(!inv.gui_open() && inv.window().is_none() && inv.cursor().is_none());
                    closed_at = Some(n);
                }
            });
            let mut first_dig = None;
            for i in 1..=30 {
                e.tick(&mut b, t0);
                let out = std::mem::take(e.outbound());
                if first_dig.is_none()
                    && out.iter().any(|o| {
                        matches!(
                            o,
                            Outbound::Dig {
                                status: crate::common::DigStatus::Start,
                                ..
                            }
                        )
                    })
                {
                    first_dig = Some(i);
                }
            }
            let _ = b;
            assert_eq!(closed_at, Some(15));
            let d = first_dig.unwrap_or_else(|| panic!("{v:?}: no dig after the close"));
            // The hands run after the behaviour: the closing tick already digs.
            assert!(d >= 15, "{v:?}: dug at tick {d} with the window open");
        }
    }

    /// `swings` counts every arm swing: the behaviour's, an action's and the held button's.
    #[test]
    fn swings_count_every_arm_swing() {
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut n = 0;
        let mut seen = Vec::new();
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            n += 1;
            ctx.set_aim(90.0, 89.5);
            if n == 1 {
                ctx.swing();
                ctx.swing();
            }
            if n == 20 {
                // Hold the left button on the stone floor: a swing every tick while digging.
                ctx.set_buttons(Buttons {
                    left: true,
                    right: false,
                });
            }
            seen.push(ctx.swings());
        });
        let mut sent = 0u64;
        for _ in 0..30 {
            e.tick(&mut b, t0);
            sent += count_swings(&std::mem::take(e.outbound()));
        }
        let _ = b;
        assert_eq!(seen[0], 2, "this tick's own swings count at once");
        assert!(sent > 10, "the held button swings: {sent}");
        // The last reading misses only the hands' swing of the last tick.
        assert_eq!(*seen.last().unwrap() + 1, sent);
        assert_eq!(e.core.swings, sent);
    }

    /// `WorldView::column` gives the stored column; light and biomes only when configured.
    #[test]
    fn column_view_and_world_config() {
        for config in [
            None,
            Some(
                ghast_world::WorldConfig::default()
                    .with_biomes(true)
                    .with_light(true),
            ),
        ] {
            let sim = crate::sim::Sim18::with(&crate::sim::SimOptions {
                world: config,
                ..crate::sim::SimOptions::default()
            });
            let mut e = Engine::new(opts(GameVersion::V1_8_9), Box::new(sim) as Box<dyn Sim>);
            join(&mut e);
            let w: &dyn WorldView = &e.sim;
            let col = w.column(0, 0).expect("loaded");
            assert_eq!(u32::from(col.raw(8, 63, 8)), w.raw_block(8, 63, 8).unwrap());
            assert_eq!(col.raw(8, 63, 8), 1 << 4);
            assert!(w.column(5, 5).is_none());
            let light = col.sky_light(8, 63, 8);
            assert_eq!(light.is_some(), config.is_some(), "{config:?}");
            let biomes = !matches!(col.biomes(), ghast_world::Biomes::None);
            assert_eq!(biomes, config.is_some(), "{config:?}");
        }
    }

    /// `after_tick` runs after the movement step with the sent pose, also once the behaviour
    /// finished; a panic there stops the behaviour only.
    #[test]
    fn after_tick_sees_the_sent_pose() {
        struct Obs {
            n: u32,
            views: Vec<(u64, Pose, u64)>,
        }
        impl Behavior for Obs {
            fn tick(&mut self, ctx: &mut TickContext<'_>) {
                self.n += 1;
                ctx.set_aim(150.0, 10.0);
                ctx.set_controls(Controls {
                    forward: true,
                    ..Controls::default()
                });
            }
            fn running(&self) -> bool {
                self.n < 5
            }
            fn after_tick(&mut self, view: &TickView<'_>) {
                self.views.push((view.tick(), *view.sent(), view.swings()));
                assert!(view.world().is_column_loaded(0, 0));
                assert_eq!(view.version(), GameVersion::V1_8_9);
            }
        }
        let mut e = engine(GameVersion::V1_8_9);
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut b = Obs {
            n: 0,
            views: Vec::new(),
        };
        let mut sent = Vec::new();
        for _ in 0..10 {
            e.tick(&mut b, t0);
            e.outbound().clear();
            sent.push(e.core.sent);
        }
        assert_eq!(b.n, 5);
        assert_eq!(b.views.len(), 10, "also after the behaviour finished");
        for (i, (_, p, _)) in b.views.iter().enumerate() {
            assert_eq!(*p, sent[i]);
        }
        assert_ne!(
            b.views[0].1.yaw, b.views[4].1.yaw,
            "the view follows the turn"
        );
    }

    /// With block entities on, a 1.8 sign update reaches the column (and the packet passes the
    /// filter); off by default.
    #[test]
    fn block_entities_follow_the_world_config() {
        use ghast_protocol::v1_8::play::clientbound as cb;
        for on in [false, true] {
            let sim = crate::sim::Sim18::with(&crate::sim::SimOptions {
                world: on.then(|| ghast_world::WorldConfig::default().with_block_entities(true)),
                ..crate::sim::SimOptions::default()
            });
            assert_eq!(sim.world_packet_ids().contains(&cb::id::UPDATE_SIGN), on);
            let mut e = Engine::new(opts(GameVersion::V1_8_9), Box::new(sim) as Box<dyn Sim>);
            join(&mut e);
            let raw = RawPacket::from_packet(&cb::UpdateSign {
                location: ghast_protocol::BlockPos::new(3, 64, 4),
                text1: "\"Hello\"".into(),
                text2: "\"\"".into(),
                text3: "\"\"".into(),
                text4: "\"\"".into(),
            })
            .unwrap();
            e.sim.world_packet(&raw).unwrap();
            let w: &dyn WorldView = &e.sim;
            let be = w.column(0, 0).unwrap().block_entity(3, 64, 4);
            assert_eq!(be.is_some(), on, "{be:?}");
        }
    }
}
