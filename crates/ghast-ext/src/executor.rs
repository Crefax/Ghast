//! The tick-driven executor: [`Ext`] (a [`Behavior`]) polls async tasks inside
//! [`Behavior::tick`], and [`Bot`] is the handle the tasks use.
//!
//! A task never holds the [`TickContext`]. It sends a closure ([`Bot::with`]) that the
//! executor runs with the context during the same tick, then resumes the task with the
//! result. So every action is still written inside the tick, before the tick's movement
//! packet, in call order, and the crate needs no `unsafe`.

use std::any::{Any, TypeId};
use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::{Context, Poll, Wake, Waker};

use ghast_client::{
    Behavior, BlockPos, GameMode, GameVersion, Health, Interests, Pose, TickContext, TickView, Vec3,
};

use crate::Error;
use crate::control::{
    Arbiter, Control, DEFAULT_LIMIT, Deferred, LeaseId, MAIN, OwnerId, Priority, queue_reset,
    reset_keys,
};
use crate::events::{Event, SubState};
use crate::plugin::{Plugins, TypedSub};

/// A closure run with the tick's context.
pub(crate) type Request = Box<dyn FnOnce(&mut TickContext<'_>) + Send>;
type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
/// A task waiting to be polled the first time: id, owner, future, panic hook.
type Spawned = (u64, OwnerId, BoxFuture<()>, PanicHook);
type Factory = Box<dyn FnMut(Bot) -> BoxFuture<Result<(), Error>> + Send>;

/// The raw packet ids of [`Ext::raw_packet_ids`] per version.
struct RawIds(Box<dyn Fn(GameVersion) -> Vec<i32> + Send + Sync>);
/// Gives a spawned task's handle [`Error::Panicked`].
type PanicHook = Box<dyn FnOnce(String) + Send>;

/// Most poll / request rounds in one tick (a task that loops on [`Bot::with`] without
/// waiting for a tick cannot hang the tick).
const MAX_ROUNDS: usize = 256;

/// What the bot looked like at the start of this tick (cheap copies for sync reads).
#[derive(Debug, Clone)]
pub(crate) struct Snapshot {
    pub(crate) version: GameVersion,
    pub(crate) ctx_tick: u64,
    pub(crate) pose: Pose,
    pub(crate) sent: Pose,
    pub(crate) eyes: Vec3,
    pub(crate) health: Health,
    pub(crate) world_time: Option<ghast_client::WorldTime>,
    pub(crate) server_time: Option<i64>,
    pub(crate) last_inbound: Option<std::time::Instant>,
    pub(crate) dead: bool,
    pub(crate) game_mode: GameMode,
    pub(crate) held_slot: u8,
    pub(crate) open_window: Option<i32>,
    /// A GUI is open (a container or the inventory screen).
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub(crate) gui_open: bool,
    pub(crate) entity_id: i32,
    pub(crate) dimension: String,
    pub(crate) held_cooldown: Option<ghast_client::cooldown::ItemCooldown>,
}

impl Snapshot {
    fn empty() -> Self {
        Snapshot {
            version: GameVersion::V1_8_9,
            ctx_tick: 0,
            pose: Pose::default(),
            sent: Pose::default(),
            eyes: Vec3::default(),
            health: Health::default(),
            world_time: None,
            server_time: None,
            last_inbound: None,
            dead: false,
            game_mode: GameMode::Survival,
            held_slot: 0,
            open_window: None,
            gui_open: false,
            entity_id: 0,
            dimension: String::new(),
            held_cooldown: None,
        }
    }

    fn refresh(&mut self, ctx: &TickContext<'_>) {
        self.version = ctx.version();
        self.ctx_tick = ctx.tick();
        self.pose = *ctx.pose();
        self.sent = *ctx.sent();
        self.eyes = ctx.eyes(ctx.pose());
        self.health = ctx.health();
        self.world_time = ctx.world_time();
        self.server_time = ctx.server_game_time();
        self.last_inbound = ctx.last_inbound();
        self.dead = ctx.is_dead();
        self.game_mode = ctx.game_mode();
        self.held_slot = ctx.held_slot();
        self.open_window = ctx.open_window();
        self.gui_open = ctx.inventory().gui_open();
        self.entity_id = ctx.entity_id();
        // `None` at once while no item cools down
        self.held_cooldown = ctx.held_cooldown();
        if self.dimension != ctx.dimension() {
            ctx.dimension().clone_into(&mut self.dimension);
        }
    }
}

/// State shared between the executor and the handles.
pub(crate) struct Shared {
    /// Session counter (a handle's futures fail once their session ended).
    pub(crate) session: u64,
    /// The session ended (reason), or none started yet.
    pub(crate) closed: Option<String>,
    /// Behaviour ticks of this session (frozen while the server is silent).
    pub(crate) tick: u64,
    pub(crate) snap: Snapshot,
    pub(crate) requests: VecDeque<Request>,
    pub(crate) tick_wakers: Vec<Waker>,
    pub(crate) spawned: Vec<Spawned>,
    pub(crate) aborted: Vec<u64>,
    pub(crate) next_task: u64,
    pub(crate) subs: Vec<Weak<Mutex<SubState>>>,
    /// Teleports and deaths so far (helpers fail when these change under them).
    pub(crate) teleports: u64,
    pub(crate) deaths: u64,
    /// Respawns so far (with or without a death: a dimension change too).
    pub(crate) respawns: u64,
    /// Interests the helpers asked for on top of the configured ones.
    pub(crate) extra_interests: Interests,
    /// Entity ids seen last tick (only while someone listens to events).
    entity_ids: Option<HashSet<i32>>,
    pub(crate) interrupt_on_teleport: bool,
    /// `activate_item` / `deactivate_item`.
    right: RightButton,
    /// This state itself (for requests queued from inside it).
    pub(crate) me: Weak<Mutex<Shared>>,
    /// The control leases between owners.
    pub(crate) arb: Arbiter,
    /// Futures waiting for a lease.
    lease_wakers: Vec<(LeaseId, Waker)>,
    /// Fire-and-forget values remembered while another owner held their control.
    pub(crate) deferred: Vec<Deferred>,
    /// Each owner's latest fire-and-forget values applied (with plugins only): given back
    /// once another owner held their control.
    pub(crate) standing: Vec<Deferred>,
    /// The open container window ([`Bot::open_container`]) and the lease on WINDOW its owner
    /// keeps until it is closed.
    pub(crate) window_lease: Option<(i32, crate::control::Lease)>,
    /// Installed plugins by type ([`Bot::get`]).
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub(crate) registry: Vec<(TypeId, Arc<dyn Any + Send + Sync>)>,
    /// Typed event subscriptions ([`Bot::subscribe`]).
    pub(crate) typed: Vec<(TypeId, Weak<dyn TypedSub>)>,
    /// Owner names for logs (index = owner id; 0 is the main task).
    pub(crate) owner_names: Vec<String>,
    /// Change watches ([`Bot::watch`]).
    #[cfg(feature = "plugins")]
    pub(crate) watches: crate::notify::Watches,
    /// What dropped helpers left half done ([`Bot::leave`]).
    leftovers: Vec<(OwnerId, Leftover)>,
    /// Blocks a helper waits for the server's word on ([`Bot::watch_blocks`]).
    block_watches: Vec<WatchedBlocks>,
    /// The last window clicks that ended, and in which tick ([`Bot::click`] may read late).
    clicks: VecDeque<(u64, ghast_client::inventory::ClickResult)>,
    /// The last client tick with an item use step ([`Bot::consume`] may read late).
    pub(crate) use_step: u64,
    /// The path finder's walks under way ([`Bot::walk`]).
    pub(crate) walks: Arc<crate::walk::Walks>,
    /// Owners already warned about raw writes to controls another owner held.
    #[cfg(debug_assertions)]
    raw_warned: Vec<OwnerId>,
}

/// The ids of the tracked entities other than our own (`None`: entity tracking is off).
fn entity_id_set(ctx: &TickContext<'_>) -> Option<HashSet<i32>> {
    let es = ctx.entities()?;
    let me = es.self_id();
    Some(
        es.iter()
            .map(|e| e.id())
            .filter(|id| Some(*id) != me)
            .collect(),
    )
}

/// What an item helper that was dropped halfway (a timeout, an abort) or a failed plugin
/// leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leftover {
    /// The inventory screen it opened.
    Screen,
    /// The container a failed plugin opened (its window id).
    Container(i32),
    /// A stack on the cursor, from slot `from` of `window` (`None`: the inventory screen).
    Cursor { window: Option<i32>, from: i16 },
}

impl Leftover {
    /// Puts it right; `false`: not possible in this tick (a click in flight, the player is
    /// turning).
    fn done(self, ctx: &mut TickContext<'_>) -> bool {
        use ghast_client::ClickRefused as No;
        use ghast_client::inventory::{Click, ClickError};
        let r = match self {
            Leftover::Screen => {
                if !ctx.inventory().inventory_open() {
                    return true;
                }
                ctx.close_window()
            }
            Leftover::Container(id) => {
                if ctx.open_window() != Some(id) {
                    return true;
                }
                ctx.close_window()
            }
            Leftover::Cursor { window, from } => {
                if ctx.inventory().cursor().is_none() || ctx.open_window() != window {
                    return true;
                }
                let back = Click::Pickup {
                    slot: from,
                    right: false,
                };
                ctx.click(back).map(|_| ())
            }
        };
        !matches!(
            r,
            Err(No::Turning | No::Inventory(ClickError::SameTick | ClickError::Pending))
        )
    }
}

/// The blocks of a [`BlockWatch`] and whether the server sent each of them.
struct WatchedBlocks {
    id: u64,
    blocks: Vec<WatchedBlock>,
    /// The server sent the whole player inventory.
    synced: bool,
}

/// One block of a [`WatchedBlocks`].
struct WatchedBlock {
    pos: BlockPos,
    /// Its state when the watch began.
    before: Option<u32>,
    /// The server sent it.
    seen: bool,
    /// The server sent it as another state (it may have changed back since).
    changed: bool,
}

/// Notes the block updates the server sends for a few positions ([`Bot::watch_blocks`]),
/// changed or not, and whether it sent the player inventory: they tell the server's answer from
/// the client's own prediction on the versions that do not acknowledge a placement. The executor
/// notes them, so a task that reads late misses none. Ends when dropped.
pub(crate) struct BlockWatch {
    bot: Bot,
    id: u64,
}

impl BlockWatch {
    /// Its id, for [`Shared::clear_watch`].
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Whether the server sent each block since (the order of the positions).
    pub(crate) fn seen(&self) -> Vec<bool> {
        let s = self.bot.lock();
        let w = s.block_watches.iter().find(|w| w.id == self.id);
        w.map_or_else(Vec::new, |w| w.blocks.iter().map(|b| b.seen).collect())
    }

    /// Whether the server sent one of the blocks as another state than it had.
    pub(crate) fn changed(&self) -> bool {
        let s = self.bot.lock();
        let w = s.block_watches.iter().find(|w| w.id == self.id);
        w.is_some_and(|w| w.blocks.iter().any(|b| b.changed))
    }

    /// Whether the server sent the whole player inventory since.
    pub(crate) fn synced(&self) -> bool {
        let s = self.bot.lock();
        s.block_watches.iter().any(|w| w.id == self.id && w.synced)
    }
}

impl Drop for BlockWatch {
    fn drop(&mut self) {
        let id = self.id;
        self.bot.lock().block_watches.retain(|w| w.id != id);
    }
}

/// The right button of [`Bot::activate_item`] / [`Bot::deactivate_item`]. Vanilla counts a
/// key's presses between two ticks; the client only sees the buttons' state at its tick, so
/// a press and a release in one tick (or a release and a new press) would be lost: the
/// button changes once per tick, later changes wait for the next ticks, in order.
#[derive(Default)]
struct RightButton {
    /// The tick of the last change.
    changed: Option<u64>,
    /// Changes for later ticks (`true` = down).
    queue: VecDeque<bool>,
}

impl Shared {
    /// Presses (`down`) or releases the right button now, or in a later tick when it
    /// already changed in this one.
    pub(crate) fn set_right(&mut self, ctx: &mut TickContext<'_>, down: bool) {
        if self.right_free() {
            self.apply_right(ctx, down);
        } else {
            self.right.queue.push_back(down);
        }
    }

    /// One click of the right button: down now, up at the start of the next tick, whatever
    /// happens to the caller. `false`: the button is busy with a click before (nothing done,
    /// try in the next tick).
    pub(crate) fn click_right(&mut self, ctx: &mut TickContext<'_>) -> bool {
        let free = self.right_free();
        if free {
            self.set_right(ctx, true);
            self.set_right(ctx, false);
        }
        free
    }

    /// Whether the right button may change in this tick: it did not yet, and no change waits.
    pub(crate) fn right_free(&self) -> bool {
        self.right.changed != Some(self.tick) && self.right.queue.is_empty()
    }

    /// Sets the buttons (a release lets go of both); whether the right one changed.
    fn apply_right(&mut self, ctx: &mut TickContext<'_>, down: bool) -> bool {
        let was = ctx.buttons().right;
        ctx.set_buttons(ghast_client::Buttons {
            left: false,
            right: down,
        });
        let changed = was != down;
        if changed {
            self.right.changed = Some(self.tick);
        }
        changed
    }

    /// At the start of a tick: the next queued change (ones that change nothing go too).
    fn next_right(&mut self, ctx: &mut TickContext<'_>) {
        while let Some(down) = self.right.queue.pop_front() {
            if self.apply_right(ctx, down) {
                break;
            }
        }
    }

    /// Drops the queued right-button changes (a hand-over of the hands).
    pub(crate) fn clear_right(&mut self) {
        self.right.queue.clear();
    }

    fn new(me: Weak<Mutex<Shared>>) -> Self {
        Shared {
            session: 0,
            closed: Some("not started".into()),
            tick: 0,
            snap: Snapshot::empty(),
            requests: VecDeque::new(),
            tick_wakers: Vec::new(),
            spawned: Vec::new(),
            aborted: Vec::new(),
            next_task: 1,
            subs: Vec::new(),
            teleports: 0,
            deaths: 0,
            respawns: 0,
            extra_interests: Interests::NONE,
            entity_ids: None,
            interrupt_on_teleport: true,
            right: RightButton::default(),
            me,
            arb: Arbiter::new(DEFAULT_LIMIT),
            lease_wakers: Vec::new(),
            deferred: Vec::new(),
            standing: Vec::new(),
            window_lease: None,
            registry: Vec::new(),
            typed: Vec::new(),
            owner_names: vec!["main".to_owned()],
            #[cfg(feature = "plugins")]
            watches: crate::notify::Watches::default(),
            leftovers: Vec::new(),
            block_watches: Vec::new(),
            clicks: VecDeque::new(),
            use_step: 0,
            walks: Arc::default(),
            #[cfg(debug_assertions)]
            raw_warned: Vec::new(),
        }
    }

    /// Tidies up what dropped helpers left, as far as the click rules allow it in this tick.
    /// While another owner holds the windows it waits.
    fn tidy(&mut self, ctx: &mut TickContext<'_>) {
        let holder = self.arb.holder(crate::control::Control::WINDOW);
        self.leftovers
            .retain(|(owner, l)| holder.is_some_and(|h| h != *owner) || !l.done(ctx));
    }

    /// The caller goes on with the inventory screen a dropped helper left open (and closes
    /// it): `false` when there is none.
    pub(crate) fn take_screen_over(&mut self) -> bool {
        let n = self.leftovers.len();
        self.leftovers.retain(|l| l.1 != Leftover::Screen);
        self.leftovers.len() < n
    }

    /// Marks the watched blocks the server sent since the last tick, and the inventory.
    fn note_block_updates(&mut self, ev: &ghast_client::TickEvents) {
        for w in &mut self.block_watches {
            w.synced |= ev.inventory.player_synced;
            for b in &mut w.blocks {
                // dropped: too many arrived, this one may be among them
                let dropped = ev.block_updates_dropped > 0;
                b.seen |= dropped;
                b.changed |= dropped;
                for (_, raw) in ev.block_updates.iter().filter(|(p, _)| *p == b.pos) {
                    b.seen = true;
                    b.changed |= Some(*raw) != b.before;
                }
            }
        }
    }

    /// Forgets what [`BlockWatch`] `id` noted so far. Called in the tick of the click, by the
    /// closure that sends it: a task may go on ticks later, when the answer is noted already.
    pub(crate) fn clear_watch(&mut self, id: u64) {
        if let Some(w) = self.block_watches.iter_mut().find(|w| w.id == id) {
            w.synced = false;
            for b in &mut w.blocks {
                (b.seen, b.changed) = (false, false);
            }
        }
    }

    // ---- leases ----

    /// The teleport / death counters now.
    pub(crate) fn mark(&self) -> Mark {
        Mark {
            teleports: self.teleports,
            deaths: self.deaths,
        }
    }

    /// [`Bot::check`] on the locked state.
    pub(crate) fn check(&self, m: Mark) -> Result<(), Error> {
        if self.closed.is_some() {
            return Err(Error::Disconnected);
        }
        if self.deaths != m.deaths || self.snap.dead {
            return Err(Error::Died);
        }
        if self.interrupt_on_teleport && self.teleports != m.teleports {
            return Err(Error::Teleported);
        }
        Ok(())
    }

    /// Registers `waker` for lease `id` (several futures of one lease, e.g. two checkpoints
    /// of two tasks, each keep their own).
    pub(crate) fn set_waker(&mut self, id: LeaseId, waker: &Waker) {
        if !self
            .lease_wakers
            .iter()
            .any(|(i, w)| *i == id && w.will_wake(waker))
        {
            self.lease_wakers.push((id, waker.clone()));
        }
    }

    /// Forgets `waker` of lease `id` (its future is done).
    pub(crate) fn forget_waker(&mut self, id: LeaseId, waker: &Waker) {
        self.lease_wakers
            .retain(|(i, w)| !(*i == id && w.will_wake(waker)));
    }

    /// Forgets every waker of lease `id` (the lease or its request is gone).
    pub(crate) fn forget_wakers(&mut self, id: LeaseId) {
        self.lease_wakers.retain(|(i, _)| *i != id);
    }

    /// Wakes every lease waiter (they check the session, deaths and teleports).
    fn wake_leases(&mut self) {
        for (_, w) in self.lease_wakers.drain(..) {
            w.wake();
        }
    }

    /// After an arbiter change outside the tick's requests: wakes the granted waiters and
    /// queues the release of the keys of controls that moved.
    pub(crate) fn arb_changed(&mut self) {
        let c = self.arb.take_changes();
        self.wake_granted(&c.granted);
        if !c.reset.is_empty() {
            self.hand_over(&c.from);
            let me = self.me.clone();
            queue_reset(self, me, c.reset);
        }
        self.arb.recycle(c);
    }

    /// [`Shared::arb_changed`] with the tick's context at hand (keys released at once).
    fn arb_changed_now(&mut self, ctx: &mut TickContext<'_>) {
        let c = self.arb.take_changes();
        self.wake_granted(&c.granted);
        if !c.reset.is_empty() {
            self.hand_over(&c.from);
            reset_keys(ctx, self, c.reset);
        }
        self.arb.recycle(c);
    }

    /// Whether plugins are installed (more than one owner can drive the bot).
    pub(crate) fn multi(&self) -> bool {
        self.owner_names.len() > 1
    }

    fn wake_granted(&mut self, granted: &[LeaseId]) {
        if granted.is_empty() {
            return;
        }
        self.lease_wakers.retain(|(id, w)| {
            if granted.contains(id) {
                w.wake_by_ref();
                false
            } else {
                true
            }
        });
    }

    /// Applies the remembered values whose controls are free now (those of an owner that
    /// holds the control itself are dropped: its own later actions supersede them). Whether
    /// one was applied.
    fn run_deferred(&mut self, ctx: &mut TickContext<'_>) -> bool {
        let mut ran = false;
        let mut i = 0;
        while i < self.deferred.len() {
            let d = self.deferred[i];
            match self.arb.holder(d.keys.control()) {
                None => {
                    self.deferred.remove(i);
                    self.apply_keys(ctx, d.owner, d.keys);
                    ran = true;
                }
                Some(o) if o == d.owner => {
                    self.deferred.remove(i);
                }
                Some(_) => i += 1,
            }
        }
        ran
    }

    /// A raw closure of `owner` changed `wrote`: with plugins it is their last writer now;
    /// debug builds warn once per owner when another owner held one of them.
    fn raw_wrote(&mut self, owner: OwnerId, wrote: Control) {
        if self.multi() {
            self.wrote(owner, wrote);
        }
        #[cfg(debug_assertions)]
        {
            let others = wrote & self.arb.held_by_others(owner);
            if !others.is_empty() {
                self.warn_raw(owner, others);
            }
        }
    }

    /// Debug builds: warns once per owner that a raw closure wrote to a control another
    /// owner held.
    #[cfg(debug_assertions)]
    fn warn_raw(&mut self, owner: OwnerId, wrote: Control) {
        if self.raw_warned.contains(&owner) {
            return;
        }
        self.raw_warned.push(owner);
        let name = self
            .owner_names
            .get(owner as usize)
            .map_or("?", String::as_str);
        log::warn!(
            "{name}: a raw bot.with / bot.act wrote {wrote:?} while another owner held it \
             (take a lease with bot.acquire first; warned once)"
        );
    }

    fn wake_ticks(&mut self) {
        for w in self.tick_wakers.drain(..) {
            w.wake();
        }
    }

    fn wake_subs(&mut self) {
        self.subs.retain(|s| s.strong_count() > 0);
        for s in &self.subs {
            if let Some(s) = s.upgrade() {
                let mut s = lock(&s);
                if let Some(w) = s.waker.take() {
                    w.wake();
                }
            }
        }
    }

    /// After the tasks ran: a subscription made in this tick (with no subscriber before) gets
    /// the entities that exist now as its baseline, so an entity arriving before the next
    /// tick is reported as spawned (not taken into the baseline of its first published tick).
    fn entity_baseline(&mut self, ctx: &TickContext<'_>) {
        if self.entity_ids.is_none() && !self.subs.is_empty() {
            self.entity_ids = entity_id_set(ctx);
        }
    }

    /// Turns this tick's events into [`Event`]s for the subscribers. `blocks`: the block
    /// updates are the session's (it asked for them), not only a [`BlockWatch`]'s.
    fn publish(&mut self, ctx: &TickContext<'_>, blocks: bool) {
        self.subs.retain(|s| s.strong_count() > 0);
        if self.subs.is_empty() {
            self.entity_ids = None;
            return;
        }
        let ev = ctx.events();
        let mut out = Vec::new();
        if ev.joined {
            out.push(Event::Joined);
        }
        if ev.respawned {
            out.push(Event::Respawned);
        }
        for t in &ev.teleports {
            out.push(Event::Teleport(*t));
        }
        if ev.died {
            out.push(Event::Died);
        }
        if ev.health_changed {
            out.push(Event::Health(ctx.health()));
        }
        if ev.game_mode_changed {
            out.push(Event::GameMode(ctx.game_mode()));
        }
        for m in &ev.chat {
            out.push(Event::Chat(m.clone()));
        }
        if let Some(id) = ev.inventory.opened {
            out.push(Event::WindowOpened(id));
        }
        if ev.inventory.closed {
            out.push(Event::WindowClosed);
        }
        if ev.inventory.player_changed {
            out.push(Event::InventoryChanged);
        }
        for c in &ev.inventory.clicks {
            out.push(Event::Click(*c));
        }
        for (pos, raw) in ev.block_updates.iter().filter(|_| blocks) {
            out.push(Event::BlockUpdate {
                pos: *pos,
                raw: *raw,
            });
        }
        for h in ev.hud() {
            out.push(Event::Hud(h.clone()));
        }
        for t in ev.tab_completions() {
            out.push(Event::TabComplete(t.clone()));
        }
        for s in ev.signs() {
            out.push(Event::Sign(*s));
        }
        for s in ev.sleep() {
            out.push(Event::Sleep(*s));
        }
        for f in ev.fishing() {
            out.push(Event::Fishing(*f));
        }
        for p in ev.resource_packs() {
            out.push(Event::ResourcePack(p.clone()));
        }
        for e in ev.entities() {
            if let ghast_client::entity::Event::PickedUp(p) = e {
                out.push(Event::PickedUp(*p));
            }
        }
        for r in &ev.raw {
            out.push(Event::Raw(r.clone()));
        }
        for m in ev.plugin_messages() {
            out.push(Event::PluginMessage(m.clone()));
        }
        if let Some(now) = entity_id_set(ctx) {
            if let Some(before) = &self.entity_ids {
                for id in now.difference(before) {
                    if let Some(e) = crate::find::entity_info(ctx, *id) {
                        out.push(Event::EntitySpawned(e));
                    }
                }
                for id in before.difference(&now) {
                    out.push(Event::EntityGone(*id));
                }
            }
            self.entity_ids = Some(now);
        } else {
            self.entity_ids = None;
        }
        if out.is_empty() {
            return;
        }
        for s in &self.subs {
            if let Some(s) = s.upgrade() {
                let mut s = lock(&s);
                s.queue.extend(out.iter().cloned());
                if let Some(w) = s.waker.take() {
                    w.wake();
                }
            }
        }
    }
}

/// Locks a mutex, ignoring poisoning (no lock is held while user code runs).
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A handle to the bot for async tasks: cheap to clone, `Send + Sync`.
///
/// Reads of the per-tick snapshot ([`Bot::pose`], [`Bot::health`], ...) are synchronous.
/// Everything that touches the world, the inventory or the server goes through
/// [`Bot::with`] (or a helper built on it) and runs inside the tick.
///
/// Handles work best in tasks the [`Ext`] executor polls ([`Ext::new`], [`Bot::spawn`]):
/// those resume within the same tick. A handle moved into a task of another executor (e.g.
/// a tokio task reading stdin) works too, one tick later: a loop of its own that waits for the
/// next tick and then calls [`Bot::with`] acts in every second tick. The path finder's walks and
/// [`Bot::ride_jump`], which must not miss a tick, run in this executor whoever calls them (a
/// panic in them, e.g. of a custom goal, is then [`Error::Panicked`]). That executor's wakers may be
/// called while the bot's state is locked: a waker must only schedule its task (as tokio's
/// and the usual executors' do), never poll it or call the bot itself.
#[derive(Clone)]
pub struct Bot {
    pub(crate) shared: Arc<Mutex<Shared>>,
    /// Whose handle this is: the main task or one plugin (leases arbitrate between owners).
    pub(crate) owner: OwnerId,
    /// The priority of this handle's leases.
    pub(crate) priority: Priority,
}

impl std::fmt::Debug for Bot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = lock(&self.shared);
        f.debug_struct("Bot")
            .field("session", &s.session)
            .field("tick", &s.tick)
            .field("pos", &s.snap.pose.pos)
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

impl Bot {
    fn new() -> Self {
        Bot {
            shared: Arc::new_cyclic(|me| Mutex::new(Shared::new(me.clone()))),
            owner: MAIN,
            priority: Priority::NORMAL,
        }
    }

    /// The same bot as another owner's handle (a plugin's).
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub(crate) fn as_owner(&self, owner: OwnerId, priority: Priority) -> Bot {
        Bot {
            shared: self.shared.clone(),
            owner,
            priority,
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Shared> {
        lock(&self.shared)
    }

    // ---- sync reads (start of this tick) ----

    /// Ticks this behaviour ran in the current session (it does not advance while the
    /// server is silent and the behaviour is on hold).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) {
    /// let t = bot.tick();
    /// bot.wait_ticks(20).await;
    /// assert!(bot.tick() >= t + 20);
    /// # }
    /// ```
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.lock().tick
    }

    /// The protocol version of the session.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// if bot.version() == ghast_client::GameVersion::V1_8_9 { /* ... */ }
    /// # }
    /// ```
    #[must_use]
    pub fn version(&self) -> GameVersion {
        self.lock().snap.version
    }

    /// The client pose at the start of this tick.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// let p = bot.pose().pos;
    /// println!("at {:.1} {:.1} {:.1}", p.x, p.y, p.z);
    /// # }
    /// ```
    #[must_use]
    pub fn pose(&self) -> Pose {
        self.lock().snap.pose
    }

    /// The pose the server has (the last movement packet): what it judges actions against.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// let server_yaw = bot.sent().yaw;
    /// # }
    /// ```
    #[must_use]
    pub fn sent(&self) -> Pose {
        self.lock().snap.sent
    }

    /// Eye position at the start of this tick.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// let eyes = bot.eyes();
    /// # }
    /// ```
    #[must_use]
    pub fn eyes(&self) -> Vec3 {
        self.lock().snap.eyes
    }

    /// Health, food and saturation.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// if bot.health().food < 15 { /* eat */ }
    /// # }
    /// ```
    #[must_use]
    pub fn health(&self) -> Health {
        self.lock().snap.health
    }

    /// The world's time at the start of this tick: game time and the dimension's time of day
    /// (`None` before the server's first `update_time`).
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// let night = bot
    ///     .world_time()
    ///     .and_then(|t| t.time_of_day())
    ///     .is_some_and(|t| (13_000..23_000).contains(&t));
    /// # let _ = night;
    /// # }
    /// ```
    #[must_use]
    pub fn world_time(&self) -> Option<ghast_client::WorldTime> {
        self.lock().snap.world_time
    }

    /// The server's game time as it last sent it (`None` before its first `update_time`): a
    /// clock of the server's own ticks that stands still while the server lags, unlike
    /// [`Bot::world_time`]'s age and [`Bot::tick`], which count the client's ticks. Vanilla
    /// servers send it once a second, so it moves in steps of about 20 ticks. See
    /// [`TickContext::server_game_time`](ghast_client::TickContext::server_game_time).
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// if let Some(t) = bot.server_time() {
    ///     println!("the server is at tick {t}");
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn server_time(&self) -> Option<i64> {
        self.lock().snap.server_time
    }

    /// Waits until the server's game time ([`Bot::server_time`]) has moved on by at least `n`
    /// ticks: `n` ticks of the server, however slowly it runs. The server reports its time
    /// about once a second, so the wait ends up to ~20 ticks late (use it for waits of a
    /// second or more: a crop's growth, a furnace, a respawn timer). Waits for the first
    /// update when none arrived yet. Fails with [`Error::Disconnected`] when the session ends.
    /// Worlds can have game times of their own (Bukkit's do, and so does the next server behind
    /// a proxy): after a respawn, a dimension change or a time that jumps back, the ticks
    /// counted so far stay and the count goes on from the new time.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.wait_server_ticks(200).await?; // 10 s of the server's time, lag or not
    /// # Ok(()) }
    /// ```
    pub async fn wait_server_ticks(&self, n: u64) -> Result<(), Error> {
        let n = i64::try_from(n).unwrap_or(i64::MAX);
        let mut counted = 0i64;
        // the last time read, and the world it belongs to
        let mut last: Option<i64> = None;
        let mut world = self.respawns();
        // the next update is the first of a new world: a time to start from, no progress
        let mut fresh = false;
        loop {
            let now = self.with(|ctx| ctx.server_game_time()).await?;
            let respawns = self.respawns();
            fresh |= respawns != world;
            world = respawns;
            if let Some(t) = now
                && last != now
            {
                if !fresh && let Some(old) = last {
                    counted = counted.saturating_add(t.saturating_sub(old).max(0));
                }
                last = now;
                fresh = false;
            }
            if last.is_some() && counted >= n {
                return Ok(());
            }
            self.next_tick().await;
        }
    }

    /// How long ago the last bytes from the server arrived that the client had read by this
    /// tick (zero before the first packet). The behaviour is on hold past [`ghast_client::Client::silent_hold`] (1.5 s by
    /// default), so a task sees at most about that much.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// if bot.server_silent_for() > std::time::Duration::from_millis(500) {
    ///     // lagging: don't start a long sprint now
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn server_silent_for(&self) -> std::time::Duration {
        self.lock()
            .snap
            .last_inbound
            .map(|t| t.elapsed())
            .unwrap_or_default()
    }

    /// The player is dead (see [`Bot::respawn`]).
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// if bot.is_dead() { bot.respawn(); }
    /// # }
    /// ```
    #[must_use]
    pub fn is_dead(&self) -> bool {
        self.lock().snap.dead
    }

    /// Game mode.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// let creative = bot.game_mode() == ghast_client::GameMode::Creative;
    /// # }
    /// ```
    #[must_use]
    pub fn game_mode(&self) -> GameMode {
        self.lock().snap.game_mode
    }

    /// The selected hotbar slot (0 … 8).
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// let slot = bot.held_slot();
    /// # }
    /// ```
    #[must_use]
    pub fn held_slot(&self) -> u8 {
        self.lock().snap.held_slot
    }

    /// The cooldown of the held stack, while it cools down (1.9+: an ender pearl after a throw,
    /// chorus fruit, a shield the server disabled, a 26.x `use_cooldown`; see
    /// [`ghast_client::cooldown`]). A right click with it does nothing but its packets until
    /// then. Always `None` on 1.8.9.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// if let Some(c) = bot.held_cooldown() {
    ///     println!("{} ticks left", c.ticks_left);
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn held_cooldown(&self) -> Option<ghast_client::cooldown::ItemCooldown> {
        self.lock().snap.held_cooldown.clone()
    }

    /// Waits until the held stack no longer cools down ([`Bot::held_cooldown`]; at once when
    /// it does not).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.equip("ender_pearl").await?;
    /// bot.wait_cooldown().await?;
    /// bot.activate_item(); // thrown, not refused
    /// # Ok(()) }
    /// ```
    pub async fn wait_cooldown(&self) -> Result<(), Error> {
        self.wait_until(|ctx| ctx.held_cooldown().is_none()).await
    }

    /// Id of the open container window.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// if bot.open_window().is_some() { /* a chest is open */ }
    /// # }
    /// ```
    #[must_use]
    pub fn open_window(&self) -> Option<i32> {
        self.lock().snap.open_window
    }

    /// Our entity id.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// let me = bot.entity_id();
    /// # }
    /// ```
    #[must_use]
    pub fn entity_id(&self) -> i32 {
        self.lock().snap.entity_id
    }

    /// The current dimension (`"0"` / `"-1"` / `"1"` on 1.8, the world name on 1.16).
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// let nether = bot.dimension() == "-1";
    /// # }
    /// ```
    #[must_use]
    pub fn dimension(&self) -> String {
        self.lock().snap.dimension.clone()
    }

    // ---- the tick context ----

    /// Runs `f` with this tick's [`TickContext`] and returns its result. From a task the
    /// [`Ext`] executor polls, `f` runs in the same tick (before the movement packet), so
    /// several `with` calls in a row cost no ticks. Actions inside `f` follow the usual
    /// rules (`set_aim` only for this tick, aim first and act on a later tick, ...).
    ///
    /// A panic in `f` resumes in the awaiting task. Fails with [`Error::Disconnected`] once
    /// the session ended.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let (stone, raw) = bot
    ///     .with(|ctx| {
    ///         let p = ghast_client::BlockPos::new(0, 63, 0);
    ///         (ctx.world().raw_block(p.x, p.y, p.z), ctx.broken())
    ///     })
    ///     .await?;
    /// # Ok(()) }
    /// ```
    pub fn with<R, F>(&self, f: F) -> With<R>
    where
        R: Send + 'static,
        F: FnOnce(&mut TickContext<'_>) -> R + Send + 'static,
    {
        self.with_in(None, f)
    }

    /// [`Bot::with`] for `session` (`None`: the current one): in another session it fails
    /// with [`Error::Disconnected`] without running.
    pub(crate) fn with_in<R, F>(&self, session: Option<u64>, f: F) -> With<R>
    where
        R: Send + 'static,
        F: FnOnce(&mut TickContext<'_>) -> R + Send + 'static,
    {
        let slot = Arc::new(Mutex::new(WithSlot {
            result: None,
            waker: None,
            dropped: false,
        }));
        let mut guard = DropWake(Some(slot.clone()));
        let (session, watch) = {
            let s = self.lock();
            (session.unwrap_or(s.session), self.raw_watch(&s))
        };
        let req: Request = Box::new(move |ctx| {
            let r = catch_unwind(AssertUnwindSafe(|| watch.run(ctx, f)));
            // Ran: the guard gives up its slot handle (it must still be released, or every
            // request leaks its slot with the result's space).
            if let Some(slot) = guard.0.take() {
                let mut s = lock(&slot);
                s.result = Some(r);
                if let Some(w) = s.waker.take() {
                    w.wake();
                }
            }
        });
        With {
            bot: self.clone(),
            session,
            req: Some(req),
            slot,
        }
    }

    /// Queues `f` for this tick (or the next one) without waiting for it: requests run in
    /// the order they were made. For fire-and-forget actions.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// bot.act(|ctx| ctx.swing());
    /// # }
    /// ```
    pub fn act<F>(&self, f: F)
    where
        F: FnOnce(&mut TickContext<'_>) + Send + 'static,
    {
        self.act_in(None, f);
    }

    /// [`Bot::act`] for `session` (`None`: the current one): dropped in another session.
    pub(crate) fn act_in<F>(&self, session: Option<u64>, f: F)
    where
        F: FnOnce(&mut TickContext<'_>) + Send + 'static,
    {
        let mut s = self.lock();
        if s.closed.is_none() && session.is_none_or(|n| n == s.session) {
            let watch = self.raw_watch(&s);
            s.requests.push_back(Box::new(move |ctx| watch.run(ctx, f)));
        }
    }

    /// The watch of a raw closure: with plugins (and in debug builds) it notes which
    /// controls the closure wrote; without plugins in release builds it is a plain call.
    pub(crate) fn raw_watch(&self, s: &Shared) -> RawWatch {
        let on = s.multi() || cfg!(debug_assertions);
        RawWatch {
            shared: on.then(|| Arc::downgrade(&self.shared)),
            owner: self.owner,
        }
    }

    /// Waits `n` behaviour ticks (`0` returns at once). Resolves at once when the session
    /// ended.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) {
    /// bot.wait_ticks(20).await; // one second
    /// # }
    /// ```
    pub fn wait_ticks(&self, n: u64) -> WaitTicks {
        let s = self.lock();
        WaitTicks {
            bot: self.clone(),
            session: s.session,
            until: s.tick.saturating_add(n),
        }
    }

    /// Waits for the next tick.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) {
    /// loop {
    ///     if bot.health().health < 10.0 { break; }
    ///     bot.next_tick().await;
    /// }
    /// # }
    /// ```
    pub fn next_tick(&self) -> WaitTicks {
        self.wait_ticks(1)
    }

    /// Waits about `d` of game time, in whole ticks (50 ms each, rounded up).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) {
    /// bot.sleep(std::time::Duration::from_secs(2)).await;
    /// # }
    /// ```
    pub fn sleep(&self, d: std::time::Duration) -> WaitTicks {
        let ms = d.as_millis();
        self.wait_ticks(u64::try_from(ms.div_ceil(50)).unwrap_or(u64::MAX))
    }

    /// Runs `fut` and gives up after `ticks` ticks with [`Error::Timeout`] (`fut` is dropped,
    /// which cancels it; helpers release their buttons when dropped).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let pos = ghast_client::BlockPos::new(3, 64, 0);
    /// bot.timeout(200, bot.dig(pos)).await??;
    /// # Ok(()) }
    /// ```
    pub fn timeout<F: Future>(&self, ticks: u64, fut: F) -> Timeout<F> {
        Timeout {
            fut: Box::pin(fut),
            wait: self.wait_ticks(ticks),
        }
    }

    /// Waits until `cond` holds, checked once per tick with the tick's context (also at
    /// once).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// bot.wait_until(|ctx| ctx.pose().on_ground).await?;
    /// # Ok(()) }
    /// ```
    pub async fn wait_until<F>(&self, cond: F) -> Result<(), Error>
    where
        F: Fn(&TickContext<'_>) -> bool + Send + Sync + 'static,
    {
        let cond = Arc::new(cond);
        loop {
            let c = cond.clone();
            if self.with(move |ctx| c(ctx)).await? {
                return Ok(());
            }
            self.next_tick().await;
        }
    }

    /// Runs `fut` as another task of this bot (polled by the same executor, inside the
    /// ticks). It is cancelled when the session ends. The handle gives its result.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) {
    /// let b = bot.clone();
    /// let guard = bot.spawn(async move {
    ///     loop {
    ///         if b.is_dead() { b.respawn(); }
    ///         b.wait_ticks(20).await;
    ///     }
    /// });
    /// // ... later
    /// guard.abort();
    /// # }
    /// ```
    pub fn spawn<T, F>(&self, fut: F) -> JoinHandle<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let slot = Arc::new(Mutex::new(JoinSlot {
            result: None,
            waker: None,
        }));
        let done = Completer(slot.clone());
        let on_panic = slot.clone();
        let hook: PanicHook = Box::new(move |msg| {
            let mut s = lock(&on_panic);
            // Unset, or the placeholder the completer left while unwinding.
            if s.result.is_none()
                || matches!(&s.result, Some(Err(Error::Panicked(m))) if m.is_empty())
            {
                s.result = Some(Err(Error::Panicked(msg)));
                if let Some(w) = s.waker.take() {
                    w.wake();
                }
            }
        });
        let wrapped = async move {
            let v = fut.await;
            done.complete(Ok(v));
        };
        let mut s = self.lock();
        let id = s.next_task;
        s.next_task += 1;
        if s.closed.is_some() {
            drop(s);
            lock(&slot).result = Some(Err(Error::Disconnected));
        } else {
            s.spawned.push((id, self.owner, Box::pin(wrapped), hook));
        }
        JoinHandle {
            bot: self.clone(),
            id,
            slot,
        }
    }

    /// Asks the helpers' packet groups on top of the configured [`Ext::interests`] (e.g.
    /// [`Interests::ENTITIES`] for entity helpers). Better set up front with
    /// [`Ext::interests`]: a tracker started late misses entities that already exist.
    ///
    /// ```no_run
    /// # fn f(bot: ghast_ext::Bot) {
    /// bot.require(ghast_client::Interests::BLOCK_UPDATES);
    /// # }
    /// ```
    pub fn require(&self, interests: Interests) {
        let mut s = self.lock();
        s.extra_interests |= interests;
    }

    /// A helper of this owner was dropped halfway and left `l`: put right in this tick, or as
    /// soon as the click rules allow it.
    pub(crate) fn leave(&self, l: Leftover) {
        let mut s = self.lock();
        if s.closed.is_some() {
            return;
        }
        s.leftovers.push((self.owner, l));
        let weak = s.me.clone();
        s.requests.push_back(Box::new(move |ctx| {
            if let Some(sh) = weak.upgrade() {
                lock(&sh).tidy(ctx);
            }
        }));
    }

    /// Watches for the server's block updates at `blocks`, given with their states now (it
    /// collects the session's block updates meanwhile).
    pub(crate) fn watch_blocks(
        &self,
        blocks: impl IntoIterator<Item = (BlockPos, Option<u32>)>,
    ) -> BlockWatch {
        let mut s = self.lock();
        let id = s.next_task;
        s.next_task += 1;
        s.block_watches.push(WatchedBlocks {
            id,
            blocks: blocks
                .into_iter()
                .map(|(pos, before)| WatchedBlock {
                    pos,
                    before,
                    seen: false,
                    changed: false,
                })
                .collect(),
            synced: false,
        });
        BlockWatch {
            bot: self.clone(),
            id,
        }
    }

    /// Respawns so far in this session (a walk paused meanwhile fails like its follower).
    #[cfg_attr(not(feature = "pathfinder"), allow(dead_code))]
    pub(crate) fn respawns(&self) -> u64 {
        self.lock().respawns
    }

    /// How the click of `ticket`, sent in client tick `sent`, ended (`None`: not yet). Window ids
    /// and action numbers come again, so only results after that tick count.
    pub(crate) fn click_outcome(
        &self,
        ticket: ghast_client::ClickTicket,
        sent: u64,
    ) -> Option<ghast_client::inventory::ClickOutcome> {
        let s = self.lock();
        let mut ended = s.clicks.iter().filter(|(t, _)| *t > sent);
        ended
            .find(|(_, r)| ticket.matches(r))
            .map(|(_, r)| r.outcome)
    }

    /// The point where helpers that must not survive a teleport or a death started.
    pub(crate) fn mark(&self) -> Mark {
        self.lock().mark()
    }

    /// Fails when the player was teleported (if [`Ext::interrupt_on_teleport`]) or died
    /// since `m`, or is dead now (a death before `m`, e.g. a login while dead: nothing a
    /// helper does works then, and it would wait forever).
    pub(crate) fn check(&self, m: Mark) -> Result<(), Error> {
        self.lock().check(m)
    }

    /// Like [`Bot::check`] without the teleport check (a helper whose own action makes the
    /// server teleport the player, e.g. getting off a vehicle).
    pub(crate) fn check_alive(&self, m: Mark) -> Result<(), Error> {
        let s = self.lock();
        if s.closed.is_some() {
            return Err(Error::Disconnected);
        }
        if s.deaths != m.deaths || s.snap.dead {
            return Err(Error::Died);
        }
        Ok(())
    }
}

/// Teleport / death counters at a helper's start.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    teleports: u64,
    deaths: u64,
}

/// With plugins, a raw closure ([`Bot::with`], [`Bot::act`]; a lease's closures run through
/// them too) is watched: the aim, the keys, the buttons and the held slot are compared
/// around it, the owner becomes the last writer of what changed (a grant to another owner
/// releases those keys first), and debug builds warn once per owner when it wrote to a
/// control another owner held. Without plugins in release builds it is a plain call.
pub(crate) struct RawWatch {
    shared: Option<Weak<Mutex<Shared>>>,
    owner: OwnerId,
}

impl RawWatch {
    #[inline]
    pub(crate) fn run<R>(
        &self,
        ctx: &mut TickContext<'_>,
        f: impl FnOnce(&mut TickContext<'_>) -> R,
    ) -> R {
        let Some(shared) = &self.shared else {
            return f(ctx);
        };
        let before = Keys::read(ctx);
        let r = f(ctx);
        let wrote = before.changed(&Keys::read(ctx));
        if !wrote.is_empty()
            && let Some(sh) = shared.upgrade()
        {
            lock(&sh).raw_wrote(self.owner, wrote);
        }
        r
    }
}

/// What a raw closure may change of the controls.
#[derive(PartialEq)]
struct Keys {
    aim: (f32, f32),
    controls: ghast_client::Controls,
    buttons: ghast_client::Buttons,
    slot: u8,
}

impl Keys {
    fn read(ctx: &TickContext<'_>) -> Keys {
        Keys {
            aim: ctx.aim(),
            controls: ctx.controls(),
            buttons: ctx.buttons(),
            slot: ctx.held_slot(),
        }
    }

    fn changed(&self, after: &Keys) -> Control {
        let mut c = Control::NONE;
        if self.aim != after.aim {
            c |= Control::LOOK;
        }
        if self.controls != after.controls {
            c |= Control::MOVE;
        }
        if self.buttons != after.buttons || self.slot != after.slot {
            c |= Control::HANDS;
        }
        c
    }
}

struct WithSlot<R> {
    result: Option<std::thread::Result<R>>,
    waker: Option<Waker>,
    /// The request was dropped without running (the session ended).
    dropped: bool,
}

/// Wakes the waiting future when a request is dropped without running.
struct DropWake<R>(Option<Arc<Mutex<WithSlot<R>>>>);

impl<R> Drop for DropWake<R> {
    fn drop(&mut self) {
        if let Some(slot) = self.0.take() {
            let mut s = lock(&slot);
            s.dropped = true;
            if let Some(w) = s.waker.take() {
                w.wake();
            }
        }
    }
}

/// The future of [`Bot::with`].
#[must_use = "futures do nothing unless awaited"]
pub struct With<R> {
    bot: Bot,
    session: u64,
    req: Option<Request>,
    slot: Arc<Mutex<WithSlot<R>>>,
}

impl<R> std::fmt::Debug for With<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("With")
            .field("sent", &self.req.is_none())
            .finish()
    }
}

impl<R> Future for With<R> {
    type Output = Result<R, Error>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        if let Some(req) = this.req.take() {
            let mut s = this.bot.lock();
            if s.closed.is_some() || s.session != this.session {
                return Poll::Ready(Err(Error::Disconnected));
            }
            lock(&this.slot).waker = Some(cx.waker().clone());
            s.requests.push_back(req);
            return Poll::Pending;
        }
        let mut slot = lock(&this.slot);
        match slot.result.take() {
            Some(Ok(v)) => Poll::Ready(Ok(v)),
            Some(Err(panic)) => {
                drop(slot);
                std::panic::resume_unwind(panic)
            }
            None if slot.dropped => Poll::Ready(Err(Error::Disconnected)),
            None => {
                slot.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// The future of [`Bot::wait_ticks`].
#[must_use = "futures do nothing unless awaited"]
#[derive(Debug)]
pub struct WaitTicks {
    bot: Bot,
    session: u64,
    until: u64,
}

impl Future for WaitTicks {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut s = self.bot.lock();
        if s.closed.is_some() || s.session != self.session || s.tick >= self.until {
            return Poll::Ready(());
        }
        if !s.tick_wakers.iter().any(|w| w.will_wake(cx.waker())) {
            s.tick_wakers.push(cx.waker().clone());
        }
        Poll::Pending
    }
}

/// The future of [`Bot::timeout`].
#[must_use = "futures do nothing unless awaited"]
pub struct Timeout<F> {
    fut: Pin<Box<F>>,
    wait: WaitTicks,
}

impl<F> std::fmt::Debug for Timeout<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Timeout")
            .field("until", &self.wait.until)
            .finish()
    }
}

impl<F: Future> Future for Timeout<F> {
    type Output = Result<F::Output, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if let Poll::Ready(v) = this.fut.as_mut().poll(cx) {
            return Poll::Ready(Ok(v));
        }
        let closed = {
            let s = this.wait.bot.lock();
            s.closed.is_some() || s.session != this.wait.session
        };
        match Pin::new(&mut this.wait).poll(cx) {
            Poll::Ready(()) if closed => Poll::Ready(Err(Error::Disconnected)),
            Poll::Ready(()) => Poll::Ready(Err(Error::Timeout)),
            Poll::Pending => Poll::Pending,
        }
    }
}

thread_local! {
    /// The bot whose [`Ext`] polls its tasks on this thread now (the address of its state).
    static POLLING: std::cell::Cell<*const Mutex<Shared>> =
        const { std::cell::Cell::new(std::ptr::null()) };
}

/// Stops a task when its caller is dropped.
struct StopOnDrop<T>(JoinHandle<T>);

impl<T> Drop for StopOnDrop<T> {
    fn drop(&mut self) {
        if !self.0.is_finished() {
            self.0.abort();
        }
    }
}

impl Bot {
    /// Runs `work`, which has to act in every tick (a walk checked tick by tick, a key held for
    /// so many ticks). A task of the bot's own executor runs it itself. Any other task (a tokio
    /// task) goes on only after the tick it waited for, so it would act in every second tick at
    /// best: the executor runs `work` as a task of this owner, and the caller waits for its end.
    /// Dropping the caller drops `work` at the next tick, which cancels it as usual.
    pub(crate) async fn every_tick<T, F>(&self, work: impl FnOnce(Bot) -> F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        let work = work(self.clone());
        if POLLING.get() == Arc::as_ptr(&self.shared) {
            return work.await;
        }
        let session = self.lock().session;
        let mut task = StopOnDrop(self.spawn(work));
        match (&mut task.0).await {
            Ok(r) => r,
            // the session's end drops its tasks
            Err(Error::Cancelled) => {
                let s = self.lock();
                let ended = s.closed.is_some() || s.session != session;
                Err(if ended {
                    Error::Disconnected
                } else {
                    Error::Cancelled
                })
            }
            Err(e) => Err(e),
        }
    }
}

struct JoinSlot<T> {
    result: Option<Result<T, Error>>,
    waker: Option<Waker>,
}

/// Completes a [`JoinHandle`]; when dropped unfinished (the task was cancelled or
/// panicked) the handle gets [`Error::Cancelled`].
struct Completer<T>(Arc<Mutex<JoinSlot<T>>>);

impl<T> Completer<T> {
    fn complete(self, r: Result<T, Error>) {
        let mut s = lock(&self.0);
        s.result = Some(r);
        if let Some(w) = s.waker.take() {
            w.wake();
        }
    }
}

impl<T> Drop for Completer<T> {
    fn drop(&mut self) {
        let mut s = lock(&self.0);
        if s.result.is_none() {
            // Dropped while the task unwinds: the executor's panic hook fills in the message.
            s.result = Some(Err(if std::thread::panicking() {
                Error::Panicked(String::new())
            } else {
                Error::Cancelled
            }));
            if let Some(w) = s.waker.take() {
                w.wake();
            }
        }
    }
}

/// A spawned task ([`Bot::spawn`]): await it for its result, or [`JoinHandle::abort`] it.
/// Dropping the handle does not stop the task.
#[must_use = "dropping the handle detaches the task"]
pub struct JoinHandle<T> {
    bot: Bot,
    id: u64,
    slot: Arc<Mutex<JoinSlot<T>>>,
}

impl<T> std::fmt::Debug for JoinHandle<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinHandle").field("id", &self.id).finish()
    }
}

impl<T> JoinHandle<T> {
    /// Stops the task at the next tick (it is dropped, which cancels what it awaits).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) {
    /// let h = bot.spawn(async {});
    /// h.abort();
    /// # }
    /// ```
    pub fn abort(&self) {
        self.bot.lock().aborted.push(self.id);
    }

    /// Whether the task finished (or was cancelled).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) {
    /// let h = bot.spawn(async {});
    /// bot.next_tick().await;
    /// assert!(h.is_finished());
    /// # }
    /// ```
    #[must_use]
    pub fn is_finished(&self) -> bool {
        lock(&self.slot).result.is_some()
    }

    /// The result, once finished (taken).
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub(crate) fn take_result(self) -> Option<Result<T, Error>> {
        lock(&self.slot).result.take()
    }
}

impl<T> Future for JoinHandle<T> {
    type Output = Result<T, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut s = lock(&self.slot);
        match s.result.take() {
            Some(r) => Poll::Ready(r),
            None => {
                s.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// Wakes a task of the executor: queues its id.
struct TaskWaker {
    id: u64,
    ready: Arc<Mutex<Vec<u64>>>,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        lock(&self.ready).push(self.id);
    }

    fn wake_by_ref(self: &Arc<Self>) {
        lock(&self.ready).push(self.id);
    }
}

struct Task {
    id: u64,
    owner: OwnerId,
    fut: BoxFuture<()>,
    waker: Waker,
    on_panic: Option<PanicHook>,
}

/// What [`Ext`] does when the main task returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WhenDone {
    /// End the session (`SessionEnd::Quit` with "done", or the error). The default: the
    /// main task is the bot's `main`.
    #[default]
    Disconnect,
    /// Keep the session: other spawned tasks go on; once none are left the behaviour
    /// finishes and the player stands and answers the server.
    Stay,
}

/// A [`Behavior`] that runs async tasks inside the ticks: write a bot as sequential code.
///
/// Each session (each `Client::run`), the factory is called with a fresh [`Bot`] handle on
/// the first tick and its future becomes the main task. Every tick the executor polls the
/// tasks that are ready and runs the closures they sent ([`Bot::with`]) with the tick's
/// context, until no task can make progress in this tick. When the session ends all tasks
/// are dropped (cancelled).
///
/// ```no_run
/// use ghast_client::{Account, Client, GameVersion, Interests};
/// use ghast_ext::Ext;
///
/// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
/// let mut bot = Ext::new(|bot| async move {
///     bot.chat("hello");
///     let msg = bot.wait_for_chat(|m| m.plain().contains("bye")).await?;
///     println!("{}", msg.plain());
///     Ok(())
/// })
/// .interests(Interests::CHAT);
/// let client = Client::new("localhost:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?);
/// client.run(&mut bot).await?;
/// # Ok(()) }
/// ```
pub struct Ext {
    name: String,
    factory: Factory,
    interests: Interests,
    /// [`Ext::raw_packet_ids`].
    raw_ids: Option<RawIds>,
    when_done: WhenDone,
    auto_respawn: bool,
    interrupt_on_teleport: bool,
    bot: Bot,
    tasks: Vec<Task>,
    ready: Arc<Mutex<Vec<u64>>>,
    main: Option<JoinHandle<Result<(), Error>>>,
    result: Option<Result<(), Error>>,
    finished: bool,
    started: bool,
    /// Behaviour ticks the player has been dead (for the warning without auto-respawn).
    dead_ticks: u32,
    /// Installed plugins (empty: no cost).
    plugins: Plugins,
    /// [`Ext::yield_limit`].
    yield_limit: u64,
}

/// Behaviour ticks of death (5 s) before the warning that nobody respawns.
const DEAD_WARN_TICKS: u32 = 100;

impl std::fmt::Debug for Ext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ext")
            .field("name", &self.name)
            .field("tasks", &self.tasks.len())
            .field("result", &self.result)
            .finish_non_exhaustive()
    }
}

impl Ext {
    /// A behaviour whose main task is `main(bot)`, called once per session.
    ///
    /// ```no_run
    /// let ext = ghast_ext::Ext::new(|bot| async move {
    ///     bot.wait_ticks(100).await;
    ///     Ok(())
    /// });
    /// ```
    pub fn new<F, Fut>(mut main: F) -> Self
    where
        F: FnMut(Bot) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), Error>> + Send + 'static,
    {
        Ext {
            name: "ext".into(),
            factory: Box::new(move |bot| Box::pin(main(bot))),
            interests: Interests::CHAT,
            raw_ids: None,
            when_done: WhenDone::Disconnect,
            auto_respawn: false,
            interrupt_on_teleport: true,
            bot: Bot::new(),
            tasks: Vec::new(),
            ready: Arc::new(Mutex::new(Vec::new())),
            main: None,
            result: None,
            finished: false,
            started: false,
            dead_ticks: 0,
            plugins: Plugins::default(),
            yield_limit: DEFAULT_LIMIT,
        }
    }

    /// Installs a plugin (any order; one of each type). Its task starts every session before
    /// the main task, with a [`Bot`] handle of its own (its leases are arbitrated against the
    /// main task's); [`Bot::get`] finds it. A plugin installed twice or a missing dependency
    /// ([`crate::Plugin::check`]) ends the session at its first tick with [`Error::Plugin`],
    /// before the main task runs ([`Ext::check_plugins`] tells before connecting).
    ///
    /// ```no_run
    /// # struct AutoEat; impl ghast_ext::Plugin for AutoEat { fn name(&self) -> &str { "e" } }
    /// let ext = ghast_ext::Ext::new(|bot| async move {
    ///     bot.wait_ticks(100).await;
    ///     Ok(())
    /// })
    /// .plugin(AutoEat);
    /// ```
    #[cfg(feature = "plugins")]
    #[must_use]
    pub fn plugin<P: crate::Plugin>(mut self, plugin: P) -> Self {
        self.plugins.add(plugin, &self.bot);
        self
    }

    /// Checks the installed plugins (duplicates, [`crate::Plugin::check`]) without
    /// connecting: the error a session would end with.
    ///
    /// ```no_run
    /// # let ext = ghast_ext::Ext::new(|_bot| async { Ok(()) });
    /// if let Err(e) = ext.check_plugins() {
    ///     eprintln!("{e}");
    /// }
    /// ```
    #[cfg(feature = "plugins")]
    pub fn check_plugins(&self) -> Result<(), Error> {
        self.plugins.check()
    }

    /// Ticks a lease holder asked to yield by an [`crate::Priority::URGENT`] waiter (or by
    /// the deadlock rule: it waits for more controls while it holds some another owner waits
    /// for) keeps its controls before they are taken by force (default 40, two seconds): the
    /// holder should reach a safe checkpoint ([`crate::Lease::checkpoint`]) sooner. Asks of
    /// lower priorities never force.
    ///
    /// ```no_run
    /// # let ext = ghast_ext::Ext::new(|_bot| async { Ok(()) });
    /// let ext = ext.yield_limit(20);
    /// ```
    #[cfg(feature = "plugins")]
    #[must_use]
    pub fn yield_limit(mut self, ticks: u64) -> Self {
        self.yield_limit = ticks;
        self
    }

    /// Name for logs (default `"ext"`).
    ///
    /// ```no_run
    /// # let ext = ghast_ext::Ext::new(|_bot| async { Ok(()) });
    /// let ext = ext.name("miner");
    /// ```
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Packet groups to decode (default [`Interests::CHAT`]). Entity helpers need
    /// [`Interests::ENTITIES`] (player names also [`Interests::PLAYER_LIST`]),
    /// [`crate::Event::BlockUpdate`] needs [`Interests::BLOCK_UPDATES`].
    ///
    /// ```no_run
    /// use ghast_client::Interests;
    /// # let ext = ghast_ext::Ext::new(|_bot| async { Ok(()) });
    /// let ext = ext.interests(Interests::CHAT | Interests::ENTITIES | Interests::PLAYER_LIST);
    /// ```
    #[must_use]
    pub fn interests(mut self, interests: Interests) -> Self {
        self.interests = interests;
        self
    }

    /// Clientbound play packet ids (of the session's version) to copy undecoded, as
    /// [`Behavior::raw_packets`] (default none). Each copy reaches the [`Bot::events`]
    /// subscribers as [`crate::Event::Raw`] (and `ctx.events().raw` in [`Bot::with`] during
    /// its tick); decoding is the caller's job (`ghast_protocol::<version>::play::clientbound`,
    /// the body is a [`ghast_client::bytes::Bytes`]).
    ///
    /// ```no_run
    /// use ghast_client::GameVersion;
    /// use ghast_ext::Event;
    /// # const RECIPE_BOOK_ADD: i32 = 0;
    /// // a 26.4 packet id (from `ghast_protocol::v26_4::play::clientbound::id`)
    /// let ext = ghast_ext::Ext::new(|bot| async move {
    ///     let raw = bot.wait_for(|e| matches!(e, Event::Raw(_))).await?;
    ///     Ok(())
    /// })
    /// .raw_packet_ids(|v| match v {
    ///     GameVersion::V26_4 | GameVersion::V26_4_1 => vec![RECIPE_BOOK_ADD],
    ///     _ => Vec::new(),
    /// });
    /// ```
    #[must_use]
    pub fn raw_packet_ids(
        mut self,
        ids: impl Fn(GameVersion) -> Vec<i32> + Send + Sync + 'static,
    ) -> Self {
        self.raw_ids = Some(RawIds(Box::new(ids)));
        self
    }

    /// What happens when the main task returns (default [`WhenDone::Disconnect`]).
    ///
    /// ```no_run
    /// # let ext = ghast_ext::Ext::new(|_bot| async { Ok(()) });
    /// let ext = ext.when_done(ghast_ext::WhenDone::Stay);
    /// ```
    #[must_use]
    pub fn when_done(mut self, when: WhenDone) -> Self {
        self.when_done = when;
        self
    }

    /// Respawn at once after a death (default off: helpers fail with [`Error::Died`] and the
    /// task decides). While the player is dead (also when it joins dead) every helper fails
    /// with [`Error::Died`] at once; without auto-respawn a warning is logged once per death
    /// after 5 s of it, in case no task calls [`Bot::respawn`].
    ///
    /// ```no_run
    /// # let ext = ghast_ext::Ext::new(|_bot| async { Ok(()) });
    /// let ext = ext.auto_respawn(true);
    /// ```
    #[must_use]
    pub fn auto_respawn(mut self, on: bool) -> Self {
        self.auto_respawn = on;
        self
    }

    /// Whether running helpers (look, dig, place, walk, ...) fail with
    /// [`Error::Teleported`] when the server teleports the player (default on: after a
    /// setback the plan they made is stale).
    ///
    /// ```no_run
    /// # let ext = ghast_ext::Ext::new(|_bot| async { Ok(()) });
    /// let ext = ext.interrupt_on_teleport(false);
    /// ```
    #[must_use]
    pub fn interrupt_on_teleport(mut self, on: bool) -> Self {
        self.interrupt_on_teleport = on;
        self
    }

    /// A handle to the bot (the same one the tasks get), e.g. for a task of another
    /// executor that sends chat lines.
    ///
    /// ```no_run
    /// # let ext = ghast_ext::Ext::new(|_bot| async { Ok(()) });
    /// let bot = ext.bot();
    /// std::thread::spawn(move || bot.act(|ctx| ctx.chat("from another thread")));
    /// ```
    #[must_use]
    pub fn bot(&self) -> Bot {
        self.bot.clone()
    }

    /// The main task's result in the last session (`None` while running or if it never
    /// finished).
    ///
    /// ```no_run
    /// # let ext = ghast_ext::Ext::new(|_bot| async { Ok(()) });
    /// if let Some(Err(e)) = ext.result() { eprintln!("bot failed: {e}"); }
    /// ```
    #[must_use]
    pub fn result(&self) -> Option<&Result<(), Error>> {
        self.result.as_ref()
    }

    fn begin_session(&mut self, ctx: &mut TickContext<'_>) {
        self.tasks.clear();
        lock(&self.ready).clear();
        self.result = None;
        self.finished = false;
        self.dead_ticks = 0;
        let old_window;
        let old_walks;
        {
            let mut s = self.bot.lock();
            s.session += 1;
            s.closed = None;
            s.tick = 0;
            s.requests.clear();
            s.spawned.clear();
            s.aborted.clear();
            s.teleports = 0;
            s.deaths = 0;
            s.respawns = 0;
            s.interrupt_on_teleport = self.interrupt_on_teleport;
            s.right = RightButton::default();
            s.snap.refresh(ctx);
            s.arb = Arbiter::new(self.yield_limit);
            s.lease_wakers.clear();
            s.deferred.clear();
            s.standing.clear();
            s.leftovers.clear();
            s.clicks.clear();
            s.use_step = 0;
            // subscriptions made between two sessions belong to none
            s.typed.clear();
            #[cfg(feature = "plugins")]
            s.watches.close();
            #[cfg(debug_assertions)]
            s.raw_warned.clear();
            // dropped below, outside the lock (its drop locks)
            old_window = s.window_lease.take();
            old_walks = s.walks.session(Some(s.session));
        }
        drop(old_window);
        drop(old_walks);
        if !self.plugins.is_empty() {
            if let Err(e) = self.plugins.check() {
                log::error!("[{}] {e}", self.name);
                ctx.disconnect(format!("failed: {e}"));
                self.result = Some(Err(e));
                return;
            }
            self.plugins.start(&self.bot);
        }
        let fut = (self.factory)(self.bot.clone());
        self.main = Some(self.bot.spawn(fut));
    }

    fn end_session(&mut self, reason: &str) {
        let mut s = self.bot.lock();
        s.closed = Some(reason.to_owned());
        let reqs: Vec<Request> = s.requests.drain(..).collect();
        let spawned = std::mem::take(&mut s.spawned);
        let deferred = std::mem::take(&mut s.deferred);
        s.standing.clear();
        let window = s.window_lease.take();
        let walks = s.walks.session(None);
        s.arb.clear();
        s.wake_ticks();
        s.wake_subs();
        s.wake_leases();
        // woken below, outside the lock: a subscription's poll locks its queue first
        let typed = crate::plugin::take_typed(&mut s.typed);
        #[cfg(feature = "plugins")]
        s.watches.close();
        drop(s);
        crate::plugin::wake_all(typed);
        // Dropped outside the lock: their guards wake the waiters.
        drop(reqs);
        drop(spawned);
        drop(deferred);
        drop(window);
        drop(walks);
        self.tasks.clear();
    }

    /// The interests of the session's own parts: the builder, the plugins and
    /// [`Bot::require`] (`extra`).
    fn asked_interests(&self, extra: Interests) -> Interests {
        let i = self.interests | extra;
        if self.plugins.is_empty() {
            i
        } else {
            i | self.plugins.interests()
        }
    }

    /// A plugin's task failed: its other tasks go, its leases are released, the keys it
    /// pressed last go up (also without a lease) and the container it opened is closed.
    fn drop_owner(&mut self, owner: OwnerId, ctx: &mut TickContext<'_>) {
        // dropped outside the lock (their guards lock it)
        let mine: Vec<Task> = {
            let mut keep = Vec::with_capacity(self.tasks.len());
            let mut mine = Vec::new();
            for t in self.tasks.drain(..) {
                if t.owner == owner {
                    mine.push(t);
                } else {
                    keep.push(t);
                }
            }
            self.tasks = keep;
            mine
        };
        let spawned: Vec<Spawned> = {
            let mut s = self.bot.lock();
            let (mine, keep): (Vec<Spawned>, Vec<Spawned>) = std::mem::take(&mut s.spawned)
                .into_iter()
                .partition(|t| t.1 == owner);
            s.spawned = keep;
            mine
        };
        drop(mine);
        drop(spawned);
        let window = {
            let mut s = self.bot.lock();
            if s.window_lease
                .as_ref()
                .is_some_and(|(_, l)| l.owner() == owner)
            {
                s.window_lease.take()
            } else {
                None
            }
        };
        let container = window.as_ref().map(|(id, _)| *id);
        drop(window);
        let mut s = self.bot.lock();
        if let Some(id) = container {
            s.leftovers.push((owner, Leftover::Container(id)));
        }
        let now = s.tick;
        s.arb.remove_owner(owner, now);
        let keys = s.arb.written_by(owner);
        crate::control::reset_keys(ctx, &mut s, keys);
        s.forget_keys(owner);
        s.arb_changed_now(ctx);
    }

    /// Polls ready tasks and runs their requests until nothing moves in this tick.
    fn run(&mut self, ctx: &mut TickContext<'_>) {
        for _ in 0..MAX_ROUNDS {
            // New tasks are ready at once; aborted ones go.
            let (spawned, aborted) = {
                let mut s = self.bot.lock();
                (
                    std::mem::take(&mut s.spawned),
                    std::mem::take(&mut s.aborted),
                )
            };
            for (id, owner, fut, on_panic) in spawned {
                let waker = Waker::from(Arc::new(TaskWaker {
                    id,
                    ready: self.ready.clone(),
                }));
                self.tasks.push(Task {
                    id,
                    owner,
                    fut,
                    waker,
                    on_panic: Some(on_panic),
                });
                lock(&self.ready).push(id);
            }
            // after the new ones: a task may be aborted right after its spawn
            if !aborted.is_empty() {
                self.tasks.retain(|t| !aborted.contains(&t.id));
            }
            let mut ready = std::mem::take(&mut *lock(&self.ready));
            ready.sort_unstable();
            ready.dedup();
            for id in ready {
                let Some(i) = self.tasks.iter().position(|t| t.id == id) else {
                    continue;
                };
                let t = &mut self.tasks[i];
                let mut cx = Context::from_waker(&t.waker);
                let outer = POLLING.replace(Arc::as_ptr(&self.bot.shared));
                let polled = catch_unwind(AssertUnwindSafe(|| t.fut.as_mut().poll(&mut cx)));
                POLLING.set(outer);
                match polled {
                    Ok(Poll::Pending) => {}
                    Ok(Poll::Ready(())) => {
                        self.tasks.swap_remove(i);
                    }
                    Err(p) => {
                        let msg = panic_message(&*p);
                        log::error!("[{}] task {id} panicked: {msg}", self.name);
                        let mut t = self.tasks.swap_remove(i);
                        if let Some(h) = t.on_panic.take() {
                            h(msg);
                        }
                    }
                }
            }
            // Run the requests in order (one at a time: a request may queue more).
            let mut ran = false;
            loop {
                let r = self.bot.lock().requests.pop_front();
                let Some(r) = r else { break };
                ran = true;
                r(ctx);
            }
            let mut s = self.bot.lock();
            // remembered fire-and-forget calls whose controls are free again
            if !s.deferred.is_empty() && s.run_deferred(ctx) {
                ran = true;
            }
            if ran {
                s.snap.refresh(ctx);
            }
            let idle = s.spawned.is_empty() && s.aborted.is_empty() && s.requests.is_empty();
            drop(s);
            let idle = idle && lock(&self.ready).is_empty();
            if idle {
                return;
            }
        }
        // Normal for code that calls `with` / `block_at` in a loop (each call is a round): the
        // rest simply runs next tick, so this is no warning.
        log::debug!(
            "[{}] t{} tasks still busy after {MAX_ROUNDS} rounds: continuing next tick",
            self.name,
            ctx.tick()
        );
    }
}

/// The text of a panic payload.
pub(crate) fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_owned()
    }
}

impl Behavior for Ext {
    fn name(&self) -> &str {
        &self.name
    }

    fn interests(&self) -> Interests {
        let (extra, watch) = {
            let s = self.bot.lock();
            let watch = if s.block_watches.is_empty() {
                Interests::NONE
            } else {
                Interests::BLOCK_UPDATES
            };
            (s.extra_interests, watch)
        };
        self.asked_interests(extra) | watch
    }

    fn raw_packets(&self, version: GameVersion) -> std::borrow::Cow<'static, [i32]> {
        let own = match &self.raw_ids {
            Some(ids) => std::borrow::Cow::Owned((ids.0)(version)),
            None => std::borrow::Cow::Borrowed(&[][..]),
        };
        if self.plugins.is_empty() {
            own
        } else {
            self.plugins.raw_packets(version, own)
        }
    }

    fn start(&mut self, ctx: &mut TickContext<'_>) {
        if self.started {
            self.end_session("new session");
        }
        self.started = true;
        self.begin_session(ctx);
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let closed_window;
        {
            let mut s = self.bot.lock();
            // the container a helper opened is closed: its lease on WINDOW goes (dropped
            // outside the lock)
            closed_window = if s
                .window_lease
                .as_ref()
                .is_some_and(|(id, _)| ctx.open_window() != Some(*id))
            {
                s.window_lease.take()
            } else {
                None
            };
            s.tick += 1;
            s.snap.refresh(ctx);
            let ev = ctx.events();
            s.teleports += ev.teleports.len() as u64;
            if ev.died {
                s.deaths += 1;
            }
            if ev.respawned {
                s.respawns += 1;
            }
            if ev.died || ev.respawned {
                s.walks.lose(ev.died);
            }
            if !s.block_watches.is_empty() {
                s.note_block_updates(ev);
            }
            for r in &ev.inventory.clicks {
                if s.clicks.len() == 16 {
                    s.clicks.pop_front();
                }
                s.clicks.push_back((ctx.tick(), *r));
            }
            if !ev.item_use().is_empty() {
                s.use_step = ctx.tick();
            }
            // lease waiters fail on a death / teleport; holders asked too long lose
            if (ev.died || !ev.teleports.is_empty()) && !s.lease_wakers.is_empty() {
                s.wake_leases();
            }
            if s.arb.has_asks() {
                let now = s.tick;
                s.arb.tick(now);
                // an open container keeps WINDOW for its owner, but an urgent owner gets it
                // at once when nothing is half done (no stack on the cursor, no click in
                // flight): the window lease passes its safe checkpoint here
                if let Some((_, l)) = &s.window_lease {
                    let id = l.id();
                    let inv = ctx.inventory();
                    if s.arb.asked_urgently(id) && inv.cursor().is_none() && !inv.pending() {
                        s.arb.checkpoint(id, true, now);
                    }
                }
                s.arb_changed_now(ctx);
            }
            let blocks = s.block_watches.is_empty()
                || self
                    .asked_interests(s.extra_interests)
                    .contains(Interests::BLOCK_UPDATES);
            s.publish(ctx, blocks);
            if !s.leftovers.is_empty() {
                s.tidy(ctx);
            }
            #[cfg(feature = "plugins")]
            if !s.watches.is_empty() {
                s.watches.tick(ctx);
            }
            s.wake_ticks();
            s.next_right(ctx);
        }
        drop(closed_window);
        if !ctx.is_dead() {
            self.dead_ticks = 0;
        } else if self.auto_respawn {
            ctx.respawn();
        } else {
            self.dead_ticks = self.dead_ticks.saturating_add(1);
            if self.dead_ticks == DEAD_WARN_TICKS {
                log::warn!(
                    "[{}] t{} the player has been dead for 5 s: helpers fail with Died until \
                     it respawns; call bot.respawn() or set Ext::auto_respawn(true)",
                    self.name,
                    ctx.tick()
                );
            }
        }
        self.run(ctx);
        if !self.plugins.is_empty() {
            for (owner, name, e) in self.plugins.finished() {
                log::error!("[{}] plugin {name} failed: {e}", self.name);
                self.drop_owner(owner, ctx);
            }
        }
        self.bot.lock().entity_baseline(ctx);
        // The main task finished?
        if self.result.is_none()
            && let Some(h) = &self.main
            && h.is_finished()
        {
            let r = lock(&h.slot).result.take();
            let r = match r {
                Some(Ok(r)) => r,
                Some(Err(e)) => Err(e),
                None => Err(Error::Cancelled),
            };
            self.main = None;
            match (&r, self.when_done) {
                (Ok(()), WhenDone::Disconnect) => ctx.disconnect("done"),
                (Err(e), WhenDone::Disconnect) => ctx.disconnect(format!("failed: {e}")),
                (Ok(()), WhenDone::Stay) => {
                    log::info!("[{}] main task done", self.name);
                }
                (Err(e), WhenDone::Stay) => log::warn!("[{}] main task failed: {e}", self.name),
            }
            self.result = Some(r);
        }
        if self.result.is_some() && self.when_done == WhenDone::Stay && self.tasks.is_empty() {
            self.finished = true;
        }
    }

    fn running(&self) -> bool {
        !self.finished
    }

    fn after_tick(&mut self, view: &TickView<'_>) {
        if !self.plugins.is_empty() {
            self.plugins.after_tick(view);
        }
    }

    fn configuration_dialog(
        &mut self,
        dialog: &ghast_client::dialog::Dialog,
    ) -> Option<ghast_client::dialog::DialogAnswer> {
        self.plugins.configuration_dialog(dialog)
    }

    fn stop(&mut self, reason: &str) {
        self.end_session(reason);
        if self.result.is_none() && self.main.take().is_some() {
            self.result = Some(Err(Error::Disconnected));
        }
        self.started = false;
        if !self.plugins.is_empty() {
            self.plugins.stop(reason);
        }
    }
}

#[cfg(all(test, feature = "plugins"))]
mod tests {
    use super::*;

    /// The session's end wakes the typed subscriptions after it released the shared state: a
    /// subscription polled on another thread holds its queue and then locks the shared state,
    /// so waking it under the shared state could deadlock.
    #[test]
    fn session_end_wakes_subscriptions_outside_the_shared_lock() {
        let ext = Ext::new(|_bot| async { Ok(()) });
        let bot = ext.bot();
        let shared = bot.shared.clone();
        let sub = bot.subscribe::<u32>();
        let (free, ender) = sub.with_queue_locked(|| {
            // the queue is held, as in the middle of a poll
            let ender = std::thread::spawn(move || {
                let mut ext = ext;
                ext.end_session("test");
            });
            std::thread::sleep(std::time::Duration::from_millis(100));
            // a poll would lock the shared state now: it must not be held by the session's
            // end waiting for this queue
            let free = (0..50).any(|_| {
                let ok = shared.try_lock().is_ok();
                if !ok {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                ok
            });
            (free, ender)
        });
        ender.join().expect("the session's end finished");
        assert!(
            free,
            "the session's end held the shared state while it woke the queue"
        );
    }
}
