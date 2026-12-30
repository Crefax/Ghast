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
//!
//! # Files
//!
//! This file holds the core's state (`Core`, `CoreOptions`, `Engine`) and the engine's
//! surface for the connection; the rest is split by topic: `behavior.rs` (the contract),
//! `events.rs` ([`TickEvents`]), `inbound.rs` (`Engine::handle`) with `join.rs` (join, respawn),
//! `teleport.rs` and `own_state.rs` (health, effects, attributes, game state), `tick.rs`
//! (`Engine::tick_with`) with `keys.rs` (the buttons), `screens.rs` (the sign editor and sleep),
//! `context.rs`, `windows.rs` and `actions.rs` ([`TickContext`]), `view.rs` ([`TickView`]),
//! `items.rs` (the client's own item effects), `clicks.rs` (the version's click rules and
//! predictions), `pick.rs` (the crosshair), `creative.rs` (legacy creative inventory actions)
//! and `tests/`.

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

mod actions;
mod behavior;
mod clicks;
mod context;
mod cooldowns;
mod creative;
mod events;
mod inbound;
mod items;
mod join;
mod keys;
mod own_state;
mod packs;
mod pick;
mod plugin_channel;
mod screens;
mod teleport;
mod tick;
mod view;
mod windows;

pub use self::behavior::{Behavior, ClickRefused, ClickTicket, Idle};
pub use self::context::TickContext;
pub use self::events::{RawInbound, TeleportEvent, TeleportKind, TickEvents};
pub(crate) use self::pick::legacy_pick_margin;
pub use self::view::TickView;
// The topic files share one namespace: each starts with `use super::*`.
use self::clicks::*;
use self::cooldowns::*;
use self::events::*;
use self::inbound::*;
use self::items::*;
use self::join::*;
use self::keys::*;
use self::own_state::*;
use self::pick::*;
use self::screens::*;
use self::teleport::*;
use self::tick::*;

/// Pending chat messages kept for the behaviour; more are dropped (and counted) while the
/// behaviour is not ticking.
const MAX_PENDING_CHAT: usize = 512;

/// Sent positions kept for [`TeleportKind::Correction`] with
/// [`crate::Client::correction_history`] on (a setback goes back to the server's last accepted
/// position, which may be several packets old under lag).
const SENT_RING: u8 = 16;

impl Core {
    /// [`armed::HISTORY`]: `pos` (a position the client sent) into the ring, unless it is the
    /// last one there already (bit for bit: a player standing still is one entry).
    #[inline]
    fn record_sent(&mut self, pos: Vec3) {
        let last = self.sent_ring[usize::from(self.sent_ring_at.wrapping_sub(1) % SENT_RING)];
        if pos.x.to_bits() == last.x.to_bits()
            && pos.y.to_bits() == last.y.to_bits()
            && pos.z.to_bits() == last.z.to_bits()
        {
            return;
        }
        self.sent_ring[usize::from(self.sent_ring_at % SENT_RING)] = pos;
        self.sent_ring_at = self.sent_ring_at.wrapping_add(1);
    }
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
    /// [`crate::Client::silent_budget`], squared (`None`: off).
    pub silent_budget_sq: Option<f64>,
    /// [`crate::Client::correction_history`]: the sent-position ring is kept.
    pub correction_history: bool,
    /// [`crate::Client::click_settle_ticks`] (`None`: the inventory's default).
    pub click_settle_ticks: Option<u32>,
    pub inventory: ghast_inventory::Version,
    /// Keep the look still on a tick that dug / placed when the turn would take the
    /// crosshair off the clicked block (Grim RotationPlace re-checks with the next look).
    pub hold_turn_on_action: bool,
    /// Server resource packs: policy, timing, the version's facts ([`crate::packs`]).
    pub packs: crate::packs::PackSetup,
    /// Entities push the player (vanilla: on; off is the non-vanilla opt-in of
    /// [`crate::Client::entity_push`]).
    pub entity_push: bool,
    /// The rotation's cap per tick (yaw, pitch degrees; [`crate::Client::turn_rate`]).
    pub turn_rate: (f64, f64),
    /// A screen releases the movement keys (vanilla; [`crate::Client::gui_releases_keys`]).
    pub gui_releases_keys: bool,
    /// 1.8.9's terrain screen sends its keep-alives (vanilla; off is the opt-out of
    /// [`crate::Client::terrain_screen_keep_alive`]).
    pub terrain_screen_keep_alive: bool,
    /// [`crate::Client::max_maps`].
    pub max_maps: usize,
}

/// [`Core::armed`] bits: rare per-tick work, armed where it is asked for, so the plain tick
/// tests one byte per group instead of each condition.
pub(super) mod armed {
    /// `Core::gate_tick`: this tick sent `player_loaded` (held look).
    pub(crate) const GATE: u8 = 1;
    /// `Core::entity_push` may differ from the sim's switch.
    pub(crate) const PUSH: u8 = 2;
    /// `Core::want_flying` may be set.
    pub(crate) const FLYING: u8 = 4;
    /// Test hook: `Core::forced_look` may be set (only test builds set it).
    pub(crate) const FORCED: u8 = 8;
    /// `Core::held_slot` may differ from `Core::sent_slot`, or `Core::slot_from_server` may be
    /// set (the slot sync after the turn).
    pub(crate) const SLOT: u8 = 16;
    /// The bits handled at the turn and the slot sync (`armed_turn`), cleared there.
    pub(crate) const TURN: u8 = GATE | PUSH | FORCED | SLOT;
    /// [`crate::Client::silent_budget`] is on (set for the engine's life): the opt-in budget
    /// runs in `armed_turn`, so the plain tick tests no option for it.
    pub(crate) const BUDGET: u8 = 32;
    /// [`crate::Client::correction_history`] is on (set for the engine's life): `armed_turn`
    /// records the last sent position in the ring, so the plain tick writes none.
    pub(crate) const HISTORY: u8 = 64;
    /// The bits that send the tick to `armed_turn`.
    pub(crate) const TURN_TEST: u8 = TURN | BUDGET | HISTORY;
}

/// 1.21.4+ level loading as the tick sees it (`LevelLoadTracker`, `player_loaded`): one
/// compare per test instead of the capability and the flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LevelGate {
    /// The version has no level-load gate ([`Capabilities::player_loaded_gate`] off).
    Off,
    /// `player_loaded` was not sent yet for the current level.
    Waiting,
    /// `player_loaded` was sent for the current level.
    Loaded,
}

/// Client state shared by the connection and the behaviour context.
#[derive(Debug)]
pub(crate) struct Core {
    opts: CoreOptions,
    tick: u64,
    entity_id: i32,
    joined: bool,
    teleported_once: bool,
    /// A respawn packet came and no position since ([`TeleportKind::Respawn`]).
    respawned_unplaced: bool,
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
    /// The server's tick rate and freeze state (`ticking_state` / `ticking_step`).
    tick_rate: crate::common::TickRate,
    /// The clock tick `tick_rate` and `clocks` call for (`tick::ClockMode::of` of them).
    clock_mode: tick::ClockMode,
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
    /// The events gathered for the next behaviour tick and the ones it sees, boxed: each tick
    /// swaps them (two pointers, not two large structs).
    pending: Box<TickEvents>,
    current: Box<TickEvents>,
    out: Vec<Outbound>,
    last_inbound: Option<Instant>,
    silent: bool,
    /// [`crate::Client::silent_budget`]: the position when the server last answered, and
    /// whether the budget is spent (the movement keys held released).
    silent_anchor: Vec3,
    silent_spent: bool,
    /// With [`armed::HISTORY`]: the last [`SENT_RING`] positions sent before `sent.pos`
    /// (movement packets and teleport answers, one per tick), and the count written (the next
    /// slot is `sent_ring_at % SENT_RING`). Untouched (NaN) with the history off.
    sent_ring: [Vec3; SENT_RING as usize],
    sent_ring_at: u8,
    quit: Option<String>,
    status: String,
    hands: Hands,
    buttons: Buttons,
    /// Left presses the behaviour queued for this tick's key handling
    /// ([`TickContext::press`]); consumed (or dropped) there.
    clicks: u8,
    /// Inventory and windows (ghast-inventory).
    inv: ghast_inventory::Inventory,
    /// The look changed in the last movement step (window clicks need a still player).
    turned: bool,
    /// Our active status effects: id → amplifier.
    effects: std::collections::BTreeMap<i32, i16>,
    /// Our active status effects with durations ([`TickContext::effects`]).
    active_effects: Vec<crate::common::ActiveEffect>,
    /// The world's spawn point (`spawn_position`).
    spawn_point: Option<crate::common::SpawnPoint>,
    /// The tick of our last hurt (status or damage event; [`TickContext::last_hurt_tick`]).
    last_hurt: Option<u64>,
    /// The scoreboard teams (with [`Interests::TEAMS`]).
    teams: Option<Box<crate::teams::Teams>>,
    /// The scoreboard's objectives and scores (with [`Interests::SCOREBOARD`]).
    scoreboard: Option<Box<crate::scoreboard::Scoreboard>>,
    /// The map items (with [`Interests::MAPS`]).
    maps: Option<Box<crate::maps::Maps>>,
    /// The HUD (with [`Interests::HUD`]).
    hud: Option<Box<crate::hud::Hud>>,
    /// The server's registered plugin channels ([`crate::Client::register_plugin_channels`]).
    server_channels: Option<Box<crate::plugin_channel::ServerChannels>>,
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
    /// The entity list of the behaviour's picks (`target`, `press_preview`), kept likewise.
    spare_pick: std::cell::RefCell<PickList>,
    /// Flight wanted by the behaviour this tick ([`TickContext::set_flying`]).
    want_flying: Option<bool>,
    /// Turns held back because they would have moved the crosshair off a clicked block.
    held_turns: u64,
    /// Arm swings (main and off hand) written in finished ticks.
    swings: u64,
    /// 1.21.4+ level loading: the server said the level's chunks are coming (game event 13).
    level_load_started: bool,
    /// 1.21.4+: whether `player_loaded` was sent for the current level.
    level: LevelGate,
    /// 1.19.3+ signed chat: a chat session is ready to be announced (`setKeyPair`).
    chat_session_due: bool,
    /// 1.21.4+: this tick sent `player_loaded` (no mouse turn on it).
    gate_tick: bool,
    /// Test hook: the level-load gate's "section compiled" / "timed out" inputs.
    #[cfg(test)]
    test_gate: Option<(bool, bool)>,
    /// Ticks spent waiting for the level (vanilla lets the player in after 30 s).
    load_wait: u32,
    /// 1.8.9 `DownloadingTerrainScreen`: open from a join or a dimension change until the
    /// first position, with its tick count ([`Capabilities::terrain_screen_keep_alive`]).
    terrain_screen: Option<u32>,
    /// Server resource packs ([`crate::packs`]; `None` until one is offered).
    packs: Option<Box<crate::packs::ServerPacks>>,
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
    /// The sign editor open now (`open_sign_entity`).
    sign: Option<crate::sign::OpenSign>,
    /// The bed the player sleeps in (`PlayerEntity.isSleeping`).
    sleeping: Option<ghast_protocol::BlockPos>,
    /// `PlayerEntity.sleepTimer` / `Player.sleepCounter` (0 – 100 while asleep).
    sleep_ticks: u8,
    /// A sign editor is open, the player sleeps or is dead (`sign` or `sleeping` is set, or
    /// `dead`; [`Core::update_rare`]): the one flag the tick tests for all three, so a living
    /// bot that does none of them pays one branch where it would test each.
    rare: bool,
    /// Rare per-tick work armed where it is asked for ([`armed`] bits; a bit may stay set after
    /// its work is gone, its handler checks again): the plain tick tests one byte for all of it
    /// instead of each condition.
    armed: u8,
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
    /// Test hook: `forced_look` is where this tick's turn lands (set with `aimed`), instead of
    /// a rotation step: the look reaches the tick at the aim's turn point, not before the
    /// behaviour's actions. A flag on `forced_look` (one test on the tick, not two).
    #[cfg(test)]
    forced_aim: bool,
    /// Test hook: the crosshair of this tick's key handling (`None`: not picked: no button),
    /// recorded only while `record_hits` is set (the engine bench is a test build too: the
    /// copy is not paid on its pick ticks). A `Cell`: the out-of-line 26.x attack-range pick
    /// records it through the shared `Core` the pick query borrows.
    #[cfg(test)]
    test_hit: std::cell::Cell<Option<Crosshair>>,
    #[cfg(test)]
    record_hits: bool,
    /// The tick of the behaviour's last slot change (`u64::MAX`: none; a sentinel, so the
    /// plain tick's pick gate is one compare) and, in `pick_select_slot`, the slot selected
    /// before it (the slot vanilla's crosshair pick of that tick reads: it picks before the
    /// hotbar keys).
    #[cfg_attr(not(ghast_modern), allow(dead_code))]
    pick_select_tick: u64,
    #[cfg_attr(not(ghast_modern), allow(dead_code))]
    pick_select_slot: u8,
    /// 1.9+: our `attack_speed` attribute as the server synced it (the attack strength).
    /// The held slot and its server write count when the item use in progress was first
    /// seen ([`Capabilities::use_stop`]): use serial, then the hand's slot (255: off hand)
    /// and its server write count, or (0, item id).
    /// 1.9+: the held stack's (item, damage) as the last player tick saw it (the attack
    /// cooldown resets when it changes, [`Capabilities::cooldown_reset`]).
    cooldown_held: (i32, i16),
    /// 1.9+ item cooldowns ([`crate::cooldown`]).
    pub(crate) cooldowns: crate::cooldown::ItemCooldowns,
    use_mark: Option<(u32, u8, u16)>,
    /// The head yaw the last movement step left (the key handling's pick turns with it on 1.8,
    /// [`Capabilities::pick_head_yaw`], and for a 1.16.5 passenger); `None` before the first
    /// step and on the versions that never pick with it ([`Sim::keeps_head_yaw`]).
    head_yaw: Option<f32>,
    attack_speed: f64,
    /// 26.x: our `attack_knockback` attribute as the server synced it is above 0 (an attack
    /// that lands then slows the player without a sprint; vanilla servers never sync it).
    attack_knockback: bool,
    /// The base values of `attack_speed` and `attack_knockback` (above 0) as last synced: a
    /// 26.x respawn without `KEEP_ATTRIBUTE_MODIFIERS` keeps only these
    /// ([`Capabilities::respawn_keeps_attribute_bases`]).
    attack_bases: (f64, bool),
    /// What only the HUD shows of our own state: written when the server sends it, read by
    /// nothing on the tick.
    shown: Shown,
}

/// [`Core::shown`].
#[derive(Debug, Clone, Copy)]
struct Shown {
    experience: crate::common::Experience,
    weather: crate::common::Weather,
    /// Our `max_health` attribute as the server synced it, and its base (26.x).
    max_health: f32,
    max_health_base: f32,
    /// 1.9+: our `armor` attribute as the server synced it.
    armor: f32,
    hardcore: bool,
}

impl Default for Shown {
    fn default() -> Self {
        Shown {
            experience: Default::default(),
            weather: Default::default(),
            max_health: 20.0,
            max_health_base: 20.0,
            armor: 0.0,
            hardcore: false,
        }
    }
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
        let mut inv = ghast_inventory::Inventory::new(opts.inventory)
            .expect("the version's feature enables its ghast-inventory feature");
        if let Some(t) = opts.click_settle_ticks {
            inv.set_click_settle_ticks(t);
        }
        let entity_push = opts.entity_push;
        let gate = opts.caps.player_loaded_gate;
        let budget = opts.silent_budget_sq.is_some();
        let history = opts.correction_history;
        Core {
            opts,
            tick: 0,
            entity_id: 0,
            joined: false,
            teleported_once: false,
            respawned_unplaced: false,
            ready: false,
            pose: Pose::default(),
            sent: Pose::default(),
            rotation,
            aimed: false,
            controls: Controls::default(),
            health: Health::default(),
            clocks: crate::common::Clocks::default(),
            day_clock: None,
            tick_rate: crate::common::TickRate::default(),
            clock_mode: tick::ClockMode::Idle,
            dead: false,
            abilities: Abilities::default(),
            game_mode: GameMode::default(),
            held_slot: 0,
            sent_slot: 0,
            slot_from_server: false,
            open_window: 0,
            dimension: String::new(),
            respawn_screen: true,
            pending: Box::default(),
            current: Box::default(),
            out: Vec::with_capacity(16),
            last_inbound: None,
            silent: false,
            silent_anchor: Vec3::default(),
            silent_spent: false,
            // NaN: matches no teleport target before it is written
            sent_ring: [Vec3::new(f64::NAN, f64::NAN, f64::NAN); SENT_RING as usize],
            sent_ring_at: 0,
            quit: None,
            status: String::new(),
            hands: Hands::default(),
            buttons: Buttons::default(),
            clicks: 0,
            inv,
            turned: false,
            effects: std::collections::BTreeMap::new(),
            active_effects: Vec::new(),
            spawn_point: None,
            last_hurt: None,
            teams: None,
            scoreboard: None,
            maps: None,
            hud: None,
            server_channels: None,
            chat_events: true,
            tabs: crate::hud::TabCompleter::default(),
            cooldown_held: (-1, 0),
            cooldowns: crate::cooldown::ItemCooldowns::default(),
            use_mark: None,
            head_yaw: None,
            attack_speed: 4.0,
            attack_knockback: false,
            attack_bases: (4.0, false),
            shown: Shown::default(),
            aqua_affinity: false,
            broken_now: Vec::new(),
            pick: PickList::default(),
            spare_pick: Default::default(),
            want_flying: None,
            held_turns: 0,
            swings: 0,
            level_load_started: false,
            level: if gate {
                LevelGate::Waiting
            } else {
                LevelGate::Off
            },
            chat_session_due: false,
            gate_tick: false,
            #[cfg(test)]
            test_gate: None,
            load_wait: 0,
            terrain_screen: None,
            packs: None,
            near_loaded: 0,
            origin: Instant::now(),
            entity_push,
            entity_push_sim: entity_push,
            dialog: None,
            sign: None,
            sleeping: None,
            sleep_ticks: 0,
            rare: false,
            armed: if budget { armed::BUDGET } else { 0 }
                | if history { armed::HISTORY } else { 0 },
            screen_keys: None,
            dialogs_pending: Vec::new(),
            dialogs: Vec::new(),
            sequence: None,
            #[cfg(test)]
            forced_look: None,
            #[cfg(test)]
            forced_aim: false,
            #[cfg(test)]
            test_hit: std::cell::Cell::new(None),
            #[cfg(test)]
            record_hits: false,
            pick_select_tick: u64::MAX,
            pick_select_slot: 0,
        }
    }

    /// Recomputes [`Core::rare`] after `sign`, `sleeping` or `dead` changed.
    #[inline]
    pub(super) fn update_rare(&mut self) {
        self.rare = self.sign.is_some() || self.sleeping.is_some() || self.dead;
    }

    /// A new client player entity (join, respawn): `lastReported*` zero, looking along yaw -180
    /// (every version sets it: `flipPlayer`, `setYRot`), nothing held down, waiting for the
    /// server's position.
    fn reset_player(&mut self, why: &str) {
        self.teleported_once = false;
        self.ready = false;
        self.pose = Pose {
            yaw: -180.0,
            ..Pose::default()
        };
        self.sent = Pose::default();
        self.controls = Controls::default();
        self.aimed = false;
        self.open_window = 0;
        self.dead = false;
        self.update_rare();
        self.hands.reset();
        self.hands.attack_speed = self.attack_speed;
        // 26.x (oracle `attacks.jsonl.gz`): a new player's attack strength ticker is 0 at its
        // first key handling (the engine counts the tick there: start from a reset).
        if self.opts.caps.item_model == crate::version::ItemModel::Components {
            self.hands.cooldown_reset_pending = true;
        }
        // a new player entity has a new cooldown manager
        self.cooldowns.clear();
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
        if self.level == LevelGate::Loaded {
            self.level = LevelGate::Waiting;
        }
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

#[cfg(test)]
impl Core {
    /// Test hook: this tick's look without a rotation step ([`Core::forced_look`]).
    pub(crate) fn force_look(&mut self, look: (f32, f32)) {
        self.forced_look = Some(look);
        self.armed |= armed::FORCED;
    }

    /// Test hook: whether `player_loaded` was sent for the current level (the modern engine
    /// replays, `tests/modern.rs`).
    #[cfg(all(
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn client_loaded(&self) -> bool {
        self.level == LevelGate::Loaded
    }

    /// Test hook: the level counts as loaded (1.21.4+; no effect without the gate). Its
    /// callers (`tests/cooldowns.rs`, `tests/sleep.rs`, the modern replays) all need the three
    /// legacy versions and 26.1.
    #[cfg(all(
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_set_loaded(&mut self) {
        if self.level != LevelGate::Off {
            self.level = LevelGate::Loaded;
        }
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

impl<S: Sim> Engine<S> {
    /// Where the player is (for `engine_bench`).
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_position(&self) -> crate::common::Vec3 {
        self.core.pose.pos
    }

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

    /// Keeps the scoreboard's objectives and scores from now on ([`Interests::SCOREBOARD`];
    /// off frees them).
    pub(crate) fn track_scoreboard(&mut self, on: bool) {
        if on != self.core.scoreboard.is_some() {
            self.core.scoreboard = on.then(Box::default);
        }
    }

    /// Keeps the map items from now on ([`Interests::MAPS`]; off frees them).
    pub(crate) fn track_maps(&mut self, on: bool) {
        if on != self.core.maps.is_some() {
            let limit = self.core.opts.max_maps;
            self.core.maps = on.then(|| Box::new(crate::maps::Maps::with_limit(limit)));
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

    pub(crate) fn tick_count(&self) -> u64 {
        self.core.tick
    }
}

/// Test helper: the clientbound packet id `$name` of a modern version (a sub-version's: its
/// row's; 26.2's for any other version).
#[cfg(test)]
#[allow(unused_macros)]
macro_rules! modern_cb_id {
    ($v:expr, $name:ident) => {
        match $v.instance() {
            crate::version::GameVersion::V26_1 => {
                ghast_protocol::v26_1::play::clientbound::id::$name
            }
            #[cfg(feature = "v26_3")]
            crate::version::GameVersion::V26_3 => {
                ghast_protocol::v26_3::play::clientbound::id::$name
            }
            #[cfg(feature = "v26_4")]
            crate::version::GameVersion::V26_4 => {
                ghast_protocol::v26_4::play::clientbound::id::$name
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
        match $v.instance() {
            crate::version::GameVersion::V26_1 => {
                ghast_data::v26_1::entity_by_name($name).unwrap().id
            }
            #[cfg(feature = "v26_3")]
            crate::version::GameVersion::V26_3 => {
                ghast_data::v26_3::entity_by_name($name).unwrap().id
            }
            #[cfg(feature = "v26_4")]
            crate::version::GameVersion::V26_4 => {
                ghast_data::v26_4::entity_by_name($name).unwrap().id
            }
            _ => ghast_data::v26_2::entity_by_name($name).unwrap().id,
        }
    };
}

/// The engine replays of the modern versions' oracle goldens (`tests/modern.rs`), compiled
/// once per version with that version's modules.
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/v26_1.rs"]
mod tests_26_1;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "tests/v26_2.rs"]
mod tests_26_2;

/// The 26.3 engine replays (`tests/v26_3.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_3"
))]
#[path = "tests/v26_3.rs"]
mod tests_26_3;

/// The 26.4 engine replays (`tests/v26_4.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_4"
))]
#[path = "tests/v26_4.rs"]
mod tests_26_4;

/// Resource packs and the drop / swap actions on 1.8 – 1.16 (`tests/actions.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/actions.rs"]
mod tests_actions;

/// Attacks' effect on the player, our flags byte, released keys (`tests/combat.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "tests/combat.rs"]
mod tests_combat;

/// The client view of other entities: drawn-box picks, entity events, clocks
/// (`tests/entities.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "tests/entities.rs"]
mod tests_entities;

/// The bot's own fishing bobber on every version (`tests/fishing.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/fishing.rs"]
mod tests_fishing;
/// The HUD and tab completion on every version (`tests/hud.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "tests/hud.rs"]
mod tests_hud;

/// Map items on every version against the oracle's map packets (`tests/maps.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "tests/maps.rs"]
mod tests_maps;

/// The sign editor (and the other screens of the sign / book / bed wave) on every version
/// (`tests/screens.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "tests/screens.rs"]
mod tests_screens;
/// The sleep goldens through the engine (`tests/sleep.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3"
))]
#[path = "tests/sleep.rs"]
mod tests_sleep;

/// The legacy non-living entity physics goldens through the sim (`tests/nonliving_legacy.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/nonliving_legacy.rs"]
mod tests_nonliving_legacy;

/// The legacy goldens of the entity types with their own box through the sim
/// (`tests/boxes_legacy.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/boxes_legacy.rs"]
mod tests_boxes_legacy;

/// A new client player and its state on every version (`tests/player.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "tests/player.rs"]
mod tests_player;

/// The player's own effects, absorption, spawn point, hurts and death (`tests/self.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "tests/self.rs"]
mod tests_self;

/// Armor equips, item use events, click checks, resync signal, press preview
/// (`tests/hands.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
#[path = "tests/hands.rs"]
mod tests_hands;

/// The legacy attack and item-use goldens through the engine (`tests/combat_legacy.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/combat_legacy.rs"]
mod tests_combat_legacy;

/// The legacy creative mode actions through the engine (`tests/creative.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/creative.rs"]
mod tests_creative;

/// The 1.8.9 piston goldens through the engine (`tests/pistons_1_8.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/pistons_1_8.rs"]
mod tests_pistons_1_8;

/// Mount screen rules read off the tracked entity (`tests/mounts.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/mounts.rs"]
mod tests_mounts;

/// Item cooldowns through the engine (`tests/cooldowns.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/cooldowns.rs"]
mod tests_cooldowns;

/// The world's time on the legacy versions (`tests/time.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/time.rs"]
mod tests_time;

/// What the world view tells about the world as a whole (`tests/world_info.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/world_info.rs"]
mod tests_world_info;

/// The legacy special menus through the open-window path (`tests/menus.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/menus.rs"]
mod tests_menus;

/// `Client::record` on every version (`tests/record.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/record.rs"]
mod tests_record;

/// The engine replay of the 1.12.2 entity goldens (`tests/v1_12.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/v1_12.rs"]
mod tests_1_12;

/// The engine replay of the 1.12.2 living mount goldens (`tests/mounts_1_12.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/mounts_1_12.rs"]
mod tests_mounts_1_12;

/// The engine replay of the 1.8.9 boat goldens (`tests/v1_8.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/v1_8.rs"]
mod tests_1_8;

/// The engine replay of the 1.8.9 living mount goldens (`tests/mounts_1_8.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/mounts_1_8.rs"]
mod tests_mounts_1_8;

/// The engine replay of the 1.16.5 entity goldens (`tests/v1_16_5.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/v1_16_5.rs"]
mod tests_1_16_5;

/// Block predictions and the server's answers (26.x acks, 1.16.5 dig answers).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/predict.rs"]
mod tests_predict;

/// 26.x: a stack's own `tool` component (`tests/stack_tool.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/stack_tool.rs"]
mod tests_stack_tool;

/// Digs in adventure mode and at the world border (`tests/adventure.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/adventure.rs"]
mod tests_adventure;

/// The server's look-at turn on 1.16.5 and 26.x (`tests/face.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/face.rs"]
mod tests_face;

/// The server's tick rate and freeze state on 26.x (`tests/ticking.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/ticking.rs"]
mod tests_ticking;

/// Packets the client answers by itself, and the bounds of the waiting events (`tests/answers.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/answers.rs"]
mod tests_answers;

/// What a join, a respawn and a reconfiguration reset (`tests/levels.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/levels.rs"]
mod tests_levels;

/// Phases of the tick that hang on an option or on two things in one tick (`tests/phases.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/phases.rs"]
mod tests_phases;

/// The engine's own tests and the shared test helpers (`tests/general.rs`).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
#[path = "tests/general.rs"]
mod tests;
