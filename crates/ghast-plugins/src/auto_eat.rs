//! [`AutoEat`]: eats when the bot gets hungry, between the main task's steps.

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::Poll;

use ghast_client::inventory::Stack;
use ghast_client::{Controls, GameMode, GameVersion, TickContext};
use ghast_ext::{Block, Bot, Changes, Control, Error, ItemMatch, Lease, Notify, Plugin, Priority};

/// Foods [`AutoEat`] never eats unless [allowed](AutoEat::allow): they poison, hurt, teleport
/// or have random effects. Registry names; on 1.8.9 / 1.12.2 `pufferfish` is the raw fish
/// with damage 3.
pub const DEFAULT_DENY: &[&str] = &[
    "rotten_flesh",
    "spider_eye",
    "poisonous_potato",
    "chicken",
    "pufferfish",
    "suspicious_stew",
    "chorus_fruit",
];

/// Foods [`AutoEat`] keeps for low health (eaten only at or below
/// [`AutoEat::low_health`], then first) unless [allowed](AutoEat::allow). On 1.8.9 / 1.12.2
/// the enchanted golden apple is the golden apple with damage 1.
pub const RESERVED: &[&str] = &["golden_apple", "enchanted_golden_apple"];

/// The regeneration effect's id ([`ghast_client::common::ActiveEffect::id`]).
const REGENERATION: i8 = 10;

/// Names of items that are other items with a damage value on 1.8.9 / 1.12.2 (used when the
/// name itself is unknown in the version).
const LEGACY_ALIASES: &[(&str, &str, i16)] = &[
    ("cod", "fish", 0),
    ("salmon", "fish", 1),
    ("tropical_fish", "fish", 2),
    ("pufferfish", "fish", 3),
    ("cooked_cod", "cooked_fish", 0),
    ("cooked_salmon", "cooked_fish", 1),
    ("enchanted_golden_apple", "golden_apple", 1),
];

/// What [`AutoEat`] did, delivered to `bot.subscribe::<AutoEatEvent>()` subscribers.
///
/// ```no_run
/// use ghast_plugins::auto_eat::AutoEatEvent;
/// # async fn f(bot: ghast_ext::Bot) {
/// let mut events = bot.subscribe::<AutoEatEvent>();
/// while let Some(ev) = events.recv().await {
///     if let AutoEatEvent::NoFoodLeft = ev {
///         bot.chat("out of food");
///     }
/// }
/// # }
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AutoEatEvent {
    /// It holds the controls and starts eating `item` (registry name; the hunger points it
    /// restores).
    Started {
        /// The food's registry name in the session's version.
        item: &'static str,
        /// Hunger points it restores.
        points: i32,
    },
    /// It ate `item`; the food level is now `food`.
    Ate {
        /// The food's registry name in the session's version.
        item: &'static str,
        /// The food level after eating.
        food: i32,
    },
    /// Eating failed (the server cancelled it, the meal was cut short, the food could not be
    /// held, ...); it tries
    /// again after a pause that grows with each failure in a row.
    Failed(Error),
    /// It is hungry and has nothing it may eat (reported once until food arrives or it is
    /// no longer hungry).
    NoFoodLeft,
}

/// What [`AutoEat`] would do now ([`AutoEat::decide`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Decision {
    /// Nothing to do (not hungry, or nothing may be eaten at this food level).
    NotHungry,
    /// Eat the stack at this `PlayerInventory` index (0–8 hotbar, 9–35 main inventory);
    /// `urgent` at low health.
    Eat {
        /// `PlayerInventory` index of the food.
        index: usize,
        /// The health is at or below [`AutoEat::low_health`].
        urgent: bool,
    },
    /// Hungry, but nothing in the inventory may be eaten.
    NoFood,
}

/// Eats when the bot gets hungry: a plugin ([`ghast_ext::Ext::plugin`]).
///
/// When the food level gets low it takes all four controls (eating slows the player, so it
/// never eats on the move: a walk of the main task pauses and goes on afterwards), holds the
/// best food, eats it, selects the hotbar slot that was selected before (with the item that
/// was in it, when a food from the main inventory had to take its place) and gives the
/// controls back. It takes them only when it is going to eat, never while idle.
///
/// - **When**: at a food level of [`AutoEat::start_at`] or lower; by default as soon as the
///   most nourishing food it may eat fits without waste (`20 - food >= points`), and at 14 in
///   any case. At low health ([`AutoEat::low_health`]) at any food level below 20, so the
///   player regenerates, with [`AutoEat::urgent_priority`] instead of
///   [`AutoEat::priority`].
/// - **What**: from the hotbar and the main inventory, by hunger points: the most nourishing
///   food that fits without waste, else the one that wastes least (hotbar first on ties).
///   Never the foods in [`DEFAULT_DENY`]; golden apples ([`RESERVED`]) only at low health,
///   then first, and the next one only once the regeneration (level II or higher) of the last
///   is over. [`AutoEat::allow`] / [`AutoEat::deny`] change both lists (registry names of
///   any version; names a version does not know are ignored there).
/// - **Not**: in creative or spectator mode, while dead or asleep, or while
///   [paused](AutoEat::pause). Riding is no reason not to eat.
/// - **Only standing**: it asks for the controls only while the player stands on the ground
///   (or rides), out of water and lava and off ladders and vines, also at low health:
///   letting go of the keys in a lake, on a ladder or in the air is worse than hunger. The
///   main task's walk goes on meanwhile and pauses once it stands. At its normal priority
///   ([`Priority::HIGH`]) it never takes the controls by force: the holder gives them at
///   its next safe moment or when it is done. If the health falls to
///   [`AutoEat::low_health`] while it waits, it asks again with
///   [`AutoEat::urgent_priority`] (by force after [`ghast_ext::Ext::yield_limit`] ticks).
/// - **Open windows**: vanilla cannot eat with a screen open, and the window belongs to
///   whoever opened it (a chest the main task is filling). So while a window is open (a
///   container, the inventory screen, a server's menu) it does not eat and does not ask for
///   the controls; a window that opens while it waits for them makes it give up its place,
///   and it eats once the window is closed. At low health it does not wait: it takes the
///   controls (an open container's windows at the first tick with an empty cursor and no
///   click in flight), puts a stack left on the cursor back into the inventory
///   ([`Bot::stow_cursor`]), closes the window and eats. The owner that had the window then
///   sees it closed, as if the server had closed it: its window helpers fail
///   ([`Error::NoWindow`], [`Error::Click`] with
///   [`ghast_client::inventory::ClickError::NoScreen`]) and nothing it moved is lost. With
///   no room for the cursor's stack it leaves the window open and counts a failure.
/// - **Failures**: a server that cancels the eating, a meal cut short before the server
///   finished it ([`Error::UseInterrupted`]: the held slot or stack changed under it), a food
///   that cannot be held, a teleport in between: it waits [`AutoEat::retry_after`] ticks, twice as long after each further
///   failure in a row (up to 60 s), and tells [`AutoEatEvent::Failed`]. It looks up when the
///   crosshair is on a block a right click would use, and turns back to the aim it found
///   afterwards (not when the meal's future is dropped halfway). A meal that fails or is
///   cancelled leaves the right button released and selects the hotbar slot that was
///   selected before (not after a death or a disconnect: the slot is the next life's).
///
/// Its cost while not eating: the executor's change watch ([`Bot::watch`]: a few
/// comparisons per tick); the inventory is scanned only when the inventory, the food or the
/// health changed.
///
/// ```no_run
/// use ghast_ext::Ext;
/// use ghast_plugins::AutoEat;
///
/// let ext = Ext::new(|bot| async move {
///     bot.wait_ticks(20 * 60).await;
///     if let Some(eat) = bot.get::<AutoEat>() {
///         eat.pause(); // e.g. while trading
///     }
///     Ok(())
/// })
/// .plugin(AutoEat::new().low_health(8.0).deny("cookie"));
/// ```
#[derive(Debug)]
pub struct AutoEat {
    cfg: Config,
    paused: AtomicBool,
    eating: AtomicBool,
    eat_now: AtomicBool,
    /// Wakes the task: service calls and the watched changes.
    wake: Notify,
    scan: Mutex<Scan>,
}

#[derive(Debug, Clone)]
struct Config {
    start_at: Option<i32>,
    low_health: f32,
    priority: Priority,
    urgent_priority: Priority,
    allow: Vec<String>,
    deny: Vec<String>,
    retry_after: u64,
}

/// The longest pause after failures, in ticks.
const MAX_RETRY: u64 = 1200;

impl Default for AutoEat {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoEat {
    /// The default plugin: eats when the best food fits (at 14 at the latest), at
    /// [`Priority::HIGH`], urgently ([`Priority::URGENT`]) at or below 10 health points.
    ///
    /// ```
    /// let eat = ghast_plugins::AutoEat::new();
    /// assert!(!eat.is_eating());
    /// ```
    #[must_use]
    pub fn new() -> Self {
        AutoEat {
            cfg: Config {
                start_at: None,
                low_health: 10.0,
                priority: Priority::HIGH,
                urgent_priority: Priority::URGENT,
                allow: Vec::new(),
                deny: Vec::new(),
                retry_after: 40,
            },
            paused: AtomicBool::new(false),
            eating: AtomicBool::new(false),
            eat_now: AtomicBool::new(false),
            wake: Notify::new(),
            scan: Mutex::new(Scan::default()),
        }
    }

    /// Eats at this food level or lower (0 … 19) instead of the default rule (when the best
    /// food fits without waste, at 14 at the latest).
    ///
    /// ```
    /// let eat = ghast_plugins::AutoEat::new().start_at(16);
    /// ```
    #[must_use]
    pub fn start_at(mut self, food: i32) -> Self {
        self.cfg.start_at = Some(food.clamp(0, 19));
        self
    }

    /// Health points (20 = full) at or below which it eats at any food level below 20, with
    /// the urgent priority, and may eat golden apples (default 10).
    ///
    /// ```
    /// let eat = ghast_plugins::AutoEat::new().low_health(6.0);
    /// ```
    #[must_use]
    pub fn low_health(mut self, health: f32) -> Self {
        self.cfg.low_health = health;
        self
    }

    /// The priority of its lease while not at low health (default [`Priority::HIGH`]: it
    /// interrupts the main task's walk at its next safe point).
    ///
    /// ```
    /// use ghast_ext::Priority;
    /// let eat = ghast_plugins::AutoEat::new().priority(Priority::NORMAL);
    /// ```
    #[must_use]
    pub fn priority(mut self, priority: Priority) -> Self {
        self.cfg.priority = priority;
        self
    }

    /// The priority of its lease at low health (default [`Priority::URGENT`]).
    ///
    /// ```
    /// use ghast_ext::Priority;
    /// let eat = ghast_plugins::AutoEat::new().urgent_priority(Priority::HIGH);
    /// ```
    #[must_use]
    pub fn urgent_priority(mut self, priority: Priority) -> Self {
        self.cfg.urgent_priority = priority;
        self
    }

    /// Eats this food (a registry name, e.g. `"golden_apple"` or `"rotten_flesh"`) like any
    /// other, even when [`DEFAULT_DENY`] or [`RESERVED`] lists it. [`AutoEat::deny`] wins.
    ///
    /// ```
    /// let eat = ghast_plugins::AutoEat::new().allow("rotten_flesh");
    /// ```
    #[must_use]
    pub fn allow(mut self, name: impl Into<String>) -> Self {
        self.cfg.allow.push(name.into());
        self
    }

    /// Never eats this food (a registry name).
    ///
    /// ```
    /// let eat = ghast_plugins::AutoEat::new().deny("cookie").deny("pumpkin_pie");
    /// ```
    #[must_use]
    pub fn deny(mut self, name: impl Into<String>) -> Self {
        self.cfg.deny.push(name.into());
        self
    }

    /// Ticks to wait after a failed attempt before the next (default 40); doubles with each
    /// further failure in a row, up to 1200 ticks.
    ///
    /// ```
    /// let eat = ghast_plugins::AutoEat::new().retry_after(100);
    /// ```
    #[must_use]
    pub fn retry_after(mut self, ticks: u64) -> Self {
        self.cfg.retry_after = ticks.max(1);
        self
    }

    /// Stops eating (an eating already started finishes). Works across sessions.
    ///
    /// ```
    /// let eat = ghast_plugins::AutoEat::new();
    /// eat.pause();
    /// assert!(eat.is_paused());
    /// ```
    pub fn pause(&self) {
        self.paused.store(true, Ordering::Relaxed);
    }

    /// Eats again after [`AutoEat::pause`] (checks at once).
    ///
    /// ```
    /// let eat = ghast_plugins::AutoEat::new();
    /// eat.pause();
    /// eat.resume();
    /// assert!(!eat.is_paused());
    /// ```
    pub fn resume(&self) {
        self.paused.store(false, Ordering::Relaxed);
        self.wake.notify();
    }

    /// Whether it is paused.
    ///
    /// ```
    /// assert!(!ghast_plugins::AutoEat::new().is_paused());
    /// ```
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Eats once now, whatever the food level (below 20; at 20 only a golden apple at low
    /// health), if there is something it may eat. Does nothing while paused, dead or in
    /// creative mode.
    ///
    /// ```
    /// # fn f(bot: ghast_ext::Bot) {
    /// if let Some(eat) = bot.get::<ghast_plugins::AutoEat>() {
    ///     eat.eat_now();
    /// }
    /// # }
    /// ```
    pub fn eat_now(&self) {
        self.eat_now.store(true, Ordering::Relaxed);
        self.wake.notify();
    }

    /// Whether it holds the controls and eats now.
    ///
    /// ```
    /// assert!(!ghast_plugins::AutoEat::new().is_eating());
    /// ```
    #[must_use]
    pub fn is_eating(&self) -> bool {
        self.eating.load(Ordering::Relaxed)
    }

    /// What it would do with this food level, health and inventory (`PlayerInventory`
    /// indices 0–35 with their stacks) in `version`: the same decision the plugin takes,
    /// without a session. Ignores the game mode, pause and failures.
    ///
    /// ```
    /// use ghast_client::GameVersion;
    /// use ghast_client::inventory::Stack;
    /// use ghast_plugins::AutoEat;
    /// use ghast_plugins::auto_eat::Decision;
    /// # #[cfg(feature = "v1_8")] {
    /// let bread = Stack::new(297, 3, 0);
    /// let eat = AutoEat::new();
    /// assert_eq!(eat.decide(GameVersion::V1_8_9, 16, 20.0, [(4, &bread)]), Decision::NotHungry);
    /// assert_eq!(
    ///     eat.decide(GameVersion::V1_8_9, 15, 20.0, [(4, &bread)]),
    ///     Decision::Eat { index: 4, urgent: false }
    /// );
    /// # }
    /// ```
    #[must_use]
    pub fn decide<'a>(
        &self,
        version: GameVersion,
        food: i32,
        health: f32,
        inventory: impl IntoIterator<Item = (usize, &'a Stack)>,
    ) -> Decision {
        let diet = Diet::new(&self.cfg, version);
        let mut foods = Vec::new();
        for (index, s) in inventory {
            if let Some(points) = ghast_client::hands::food_points(version, s) {
                diet.push(&mut foods, index, s, points);
            }
        }
        self.cfg.decide(&foods, food, health, false, false)
    }

    fn lock_scan(&self) -> MutexGuard<'_, Scan> {
        self.scan
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The decision in the tick (`rescan`: the inventory changed since the last scan).
    fn evaluate(
        &self,
        ctx: &TickContext<'_>,
        rescan: bool,
        force: bool,
    ) -> (Decision, Option<Food>) {
        if !matches!(ctx.game_mode(), GameMode::Survival | GameMode::Adventure)
            || ctx.is_dead()
            || ctx.sleeping().is_some()
        {
            return (Decision::NotHungry, None);
        }
        let mut scan = self.lock_scan();
        let Scan { diet, foods } = &mut *scan;
        let Some(diet) = diet else {
            return (Decision::NotHungry, None);
        };
        if rescan {
            foods.clear();
            let inv = ctx.inventory();
            for index in 0..36 {
                if let Some(s) = inv.player(index)
                    && let Some(points) = ctx.food_points(s)
                {
                    diet.push(foods, index, s, points);
                }
            }
        }
        let h = ctx.health();
        let d = (self.cfg).decide(foods, h.food, h.health, force, regenerates(ctx));
        let food = match d {
            Decision::Eat { index, .. } => foods.iter().find(|f| f.index == index).copied(),
            _ => None,
        };
        (d, food)
    }

    /// One attempt: lease, check again, hold, eat (again while still hungry), restore the
    /// slot.
    async fn attempt(
        self: &Arc<Self>,
        bot: &Bot,
        urgent: bool,
        force: bool,
    ) -> Result<Outcome, Error> {
        let priority = if urgent {
            self.cfg.urgent_priority
        } else {
            self.cfg.priority
        };
        let bot = bot.with_priority(priority);
        let lease = if urgent {
            bot.acquire(Control::ALL).await?
        } else {
            match self.acquire_unless(&bot).await? {
                Ok(l) => l,
                Err(why) => return Ok(why),
            }
        };
        let mut restore = RestoreSlot {
            bot: &bot,
            slot: Some(bot.held_slot()),
        };
        let tool = lease.with(|ctx| ctx.inventory().held().cloned()).await?;
        // the aim it found (a look away from a chest is turned back afterwards)
        let aim = {
            let s = bot.sent();
            (s.yaw, s.pitch)
        };
        let mut outcome = Ok(Outcome::Skipped);
        let mut force = force;
        loop {
            let me = Arc::clone(self);
            // The world changed while it waited or ate: decide again, inside the lease.
            let plan = lease
                .with(move |ctx| {
                    ctx.set_controls(Controls::NONE);
                    let (d, food) = me.evaluate(ctx, true, force);
                    let window = window_open(ctx);
                    food.map(|f| {
                        (
                            Plan {
                                food: f,
                                level: ctx.health().food,
                                count: ctx.inventory().count(|s| f.key.matches(s)),
                            },
                            window,
                            matches!(d, Decision::Eat { urgent: true, .. }),
                        )
                    })
                })
                .await;
            let plan = match plan {
                Ok(Some((p, false, _))) => p,
                Ok(Some((p, true, true))) => {
                    // low health: the window goes (the cursor's stack back first)
                    if let Err(e) = close_for_eating(&bot).await {
                        outcome = Err(e);
                        break;
                    }
                    p
                }
                Ok(Some((_, true, false))) => {
                    outcome = Ok(Outcome::Window);
                    break;
                }
                Ok(None) => break,
                Err(e) => {
                    outcome = Err(e);
                    break;
                }
            };
            force = false;
            let item = ghast_ext::item_name(bot.version(), plan.food.key.id);
            let eating = Eating::start(&self.eating);
            bot.emit(AutoEatEvent::Started {
                item,
                points: plan.food.points,
            });
            let r = eat(&bot, &plan).await;
            drop(eating);
            if plan.food.reserved {
                // its effect arrives right behind the meal's end
                bot.next_tick().await;
            }
            if let Ok(Outcome::Ate) = r {
                bot.emit(AutoEatEvent::Ate {
                    item,
                    food: bot.health().food,
                });
            }
            outcome = r;
            if !matches!(outcome, Ok(Outcome::Ate)) {
                break;
            }
        }
        let slot = restore.slot.take();
        let alive = !matches!(outcome, Err(Error::Disconnected | Error::Died));
        if alive && (bot.sent().pitch - aim.1).abs() > 1.0 {
            // it looked up (the crosshair was on a block a right click uses): look back
            let _ = bot.look(aim.0, aim.1).await;
        }
        if alive
            && let Some(slot) = slot
            && bot.held_slot() != slot
        {
            bot.select_slot(slot);
            bot.next_tick().await;
        }
        if alive
            && let (Some(slot), Some(tool)) = (slot, tool)
            && let Err(e) = give_back(&bot, slot, tool).await
        {
            log::debug!("auto-eat: the held item stays in the main inventory: {e}");
        }
        drop(restore);
        drop(lease);
        outcome
    }
}

/// [`AutoEat::is_eating`] during a meal; false again also when the meal's future is dropped
/// (the session ended).
struct Eating<'a>(&'a AtomicBool);

impl<'a> Eating<'a> {
    fn start(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::Relaxed);
        Eating(flag)
    }
}

impl Drop for Eating<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// Selects the slot held before a meal when the meal's future is dropped halfway (the
/// lease is still held then: the select goes out before its release).
struct RestoreSlot<'a> {
    bot: &'a Bot,
    slot: Option<u8>,
}

impl Drop for RestoreSlot<'_> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take()
            && !self.bot.is_dead()
            && self.bot.held_slot() != slot
        {
            self.bot.select_slot(slot);
        }
    }
}

/// Whether a golden apple's regeneration (level II or higher) runs.
fn regenerates(ctx: &TickContext<'_>) -> bool {
    let mut effects = ctx.effects().iter();
    effects.any(|e| e.id == REGENERATION && e.full_amplifier != 0)
}

/// Whether a screen is open: a container, the inventory screen, a server's menu.
fn window_open(ctx: &TickContext<'_>) -> bool {
    ctx.inventory().gui_open()
}

/// Whether the player stands: on the ground (or riding, or held in a cobweb), not in water,
/// lava or powder snow and not on a climbable block. Only then does it ask for the controls:
/// a walk that lets go of the keys in a lake, on a ladder or in the air sinks or falls, and
/// in powder snow it sinks and freezes (even at low health that is worse than waiting). A
/// cobweb holds the player (it sinks at a twentieth of the speed and cannot fall hard):
/// eating there is harmless, also while it sinks.
fn stands(ctx: &TickContext<'_>) -> bool {
    if ctx.is_riding() {
        return true;
    }
    let p = ctx.pose();
    let v = ctx.version();
    let (x, z) = (p.pos.x.floor() as i32, p.pos.z.floor() as i32);
    let feet = p.pos.y.floor() as i32;
    let footing = (feet..=feet + 1).fold(Footing::Clear, |f, y| {
        let here = ctx
            .world()
            .raw_block(x, y, z)
            .map_or(Footing::Clear, |raw| footing(Block::new(v, raw)));
        f.max(here)
    });
    footing == Footing::Web || (footing == Footing::Clear && p.on_ground)
}

/// What a block at the player's feet or head means for [`stands`] (the worst one wins).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Footing {
    /// Nothing that moves the player: it stands when on the ground.
    Clear,
    /// A cobweb (1.8 / 1.12 `web`): it stands, on the ground or not.
    Web,
    /// A liquid, powder snow or a climbable block: it does not stand.
    Unsteady,
}

fn footing(b: Block) -> Footing {
    if b.is_liquid() {
        return Footing::Unsteady;
    }
    match b.name() {
        "cobweb" | "web" => Footing::Web,
        "ladder"
        | "vine"
        | "scaffolding"
        | "bubble_column"
        | "powder_snow"
        | "weeping_vines"
        | "weeping_vines_plant"
        | "twisting_vines"
        | "twisting_vines_plant"
        | "cave_vines"
        | "cave_vines_plant" => Footing::Unsteady,
        _ => Footing::Clear,
    }
}

impl AutoEat {
    /// Takes all the controls at its (not urgent) priority unless, while it waits for them, a
    /// window opens ([`Outcome::Window`]: it gives up its place) or the health falls to the
    /// low mark ([`Outcome::Urgent`]: it asks again at the urgent priority).
    async fn acquire_unless(self: &Arc<Self>, bot: &Bot) -> Result<Result<Lease, Outcome>, Error> {
        let mut acquire = pin!(bot.acquire(Control::ALL));
        let me = Arc::clone(self);
        let mut changed = pin!(async move {
            loop {
                bot.next_tick().await;
                let me = Arc::clone(&me);
                let r = bot
                    .with(move |ctx| {
                        if window_open(ctx) {
                            Some(Outcome::Window)
                        } else if matches!(
                            me.evaluate(ctx, false, false).0,
                            Decision::Eat { urgent: true, .. }
                        ) {
                            Some(Outcome::Urgent)
                        } else {
                            None
                        }
                    })
                    .await;
                match r {
                    Ok(None) => {}
                    Ok(Some(o)) => return o,
                    Err(_) => return Outcome::Window,
                }
            }
        });
        poll_fn(|cx| {
            if let Poll::Ready(r) = acquire.as_mut().poll(cx) {
                return Poll::Ready(r.map(Ok));
            }
            if let Poll::Ready(o) = changed.as_mut().poll(cx) {
                return Poll::Ready(Ok(Err(o)));
            }
            Poll::Pending
        })
        .await
    }
}

/// At low health with a window open: puts a stack on the cursor back into the inventory
/// ([`Bot::stow_cursor`]) and closes the window. Fails with [`Error::CursorHeld`] when the
/// stack finds no room.
async fn close_for_eating(bot: &Bot) -> Result<(), Error> {
    bot.stow_cursor().await?;
    bot.close_window().await
}

/// With a full hotbar, a food from the main inventory changes places with the held stack
/// ([`Bot::equip`]): puts `tool` back into hotbar slot `slot`, unless it is still there.
async fn give_back(bot: &Bot, slot: u8, tool: Stack) -> Result<(), Error> {
    let from = bot
        .with(move |ctx| {
            let inv = ctx.inventory();
            let is_tool = |s: Option<&Stack>| {
                s.is_some_and(|s| s.same_item(&tool) && s.count() == tool.count())
            };
            if is_tool(inv.hotbar(usize::from(slot))) {
                return None;
            }
            (9..36).find(|&k| is_tool(inv.player(k)))
        })
        .await?;
    match from {
        Some(k) => bot.swap_to_hotbar(k, slot).await,
        None => Ok(()),
    }
}

/// Holds and eats the planned food.
async fn eat(bot: &Bot, plan: &Plan) -> Result<Outcome, Error> {
    let key = plan.food.key;
    bot.equip(ItemMatch::from(move |s: &Stack| key.matches(s)))
        .await?;
    if bot.held_cooldown().is_some() {
        bot.wait_cooldown().await?;
    }
    match bot.consume().await {
        Ok(()) => {}
        Err(Error::WouldActivate(_)) => {
            // the crosshair is on a chest, a door, ...: look up and try again
            bot.look(bot.sent().yaw, -90.0).await?;
            match bot.consume().await {
                Err(Error::NotHungry) => return Ok(Outcome::Skipped),
                r => r?,
            }
        }
        Err(Error::NotHungry) => return Ok(Outcome::Skipped),
        Err(e) => return Err(e),
    }
    let level = bot.health().food;
    let left = bot
        .count(ItemMatch::from(move |s: &Stack| key.matches(s)))
        .await?;
    if level > plan.level || left < plan.count {
        Ok(Outcome::Ate)
    } else {
        // the use ended without the food: the server cancelled it
        Err(Error::CannotUse)
    }
}

impl Plugin for AutoEat {
    fn name(&self) -> &str {
        "auto-eat"
    }

    fn priority(&self) -> Priority {
        self.cfg.priority
    }

    async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
        {
            let mut scan = self.lock_scan();
            scan.diet = Some(Diet::new(&self.cfg, bot.version()));
            scan.foods.clear();
        }
        bot.watch(
            &self.wake,
            Changes::INVENTORY
                | Changes::HEALTH
                | Changes::DIED
                | Changes::RESPAWNED
                | Changes::GAME_MODE
                | Changes::SLEEP
                | Changes::WINDOW,
        );
        let mut rescan = true;
        let mut fails = 0u32;
        let mut retry_at: Option<u64> = None;
        let mut reported_empty = false;
        loop {
            let waiting = retry_at.is_some_and(|t| bot.tick() < t);
            // hungry but not standing (swimming, climbing, in the air): look again next tick
            let mut unsteady = false;
            // a golden apple's effect runs: no watched change tells its end
            let mut regenerating = false;
            if !waiting && !self.is_paused() {
                let force = self.eat_now.load(Ordering::Relaxed);
                let me = Arc::clone(&self);
                // the session's end (Error::Disconnected) ends the task normally
                let (decision, window, standing, regen) = bot
                    .with(move |ctx| {
                        (
                            me.evaluate(ctx, rescan, force).0,
                            window_open(ctx),
                            stands(ctx),
                            regenerates(ctx),
                        )
                    })
                    .await?;
                rescan = false;
                regenerating = regen;
                match decision {
                    // a window is open: eat once it is closed (at low health: now)
                    Decision::Eat { urgent: false, .. } if window => {}
                    // the controls are asked for only while the player stands
                    Decision::Eat { .. } if !standing => unsteady = true,
                    Decision::Eat { urgent, .. } => {
                        self.eat_now.store(false, Ordering::Relaxed);
                        reported_empty = false;
                        match self.attempt(&bot, urgent, force).await {
                            Ok(Outcome::Ate) => {
                                fails = 0;
                                retry_at = None;
                            }
                            // a window opened meanwhile: again once it is closed
                            Ok(Outcome::Window) => {
                                if force {
                                    self.eat_now.store(true, Ordering::Relaxed);
                                }
                            }
                            Ok(Outcome::Skipped) => {}
                            // low health now: ask again at once, urgently
                            Ok(Outcome::Urgent) => continue,
                            Err(Error::Disconnected) => return Err(Error::Disconnected),
                            // dead: nothing to do until the respawn (an inventory event)
                            Err(Error::Died) => {}
                            Err(e) => {
                                fails = fails.saturating_add(1);
                                let pause = self
                                    .cfg
                                    .retry_after
                                    .saturating_mul(1 << (fails - 1).min(10))
                                    .min(MAX_RETRY);
                                log::debug!("auto-eat: {e}; next try in {pause} ticks");
                                retry_at = Some(bot.tick() + pause);
                                bot.emit(AutoEatEvent::Failed(e));
                            }
                        }
                        rescan = true;
                    }
                    Decision::NoFood => {
                        self.eat_now.store(false, Ordering::Relaxed);
                        if !reported_empty {
                            reported_empty = true;
                            bot.emit(AutoEatEvent::NoFoodLeft);
                        }
                    }
                    Decision::NotHungry => {
                        self.eat_now.store(false, Ordering::Relaxed);
                        reported_empty = false;
                    }
                }
            }
            // Wait for a watched change, a command, or the end of the pause.
            let ticks = if unsteady {
                Some(1)
            } else {
                let retry = retry_at.map(|t| t.saturating_sub(bot.tick()).max(1));
                let look = regenerating.then_some(20);
                [retry, look].into_iter().flatten().min()
            };
            let why = self.wake.wait(&bot, ticks).await?;
            if why.intersects(Changes::INVENTORY | Changes::RESPAWNED) {
                rescan = true;
            }
            if retry_at.is_some_and(|t| bot.tick() >= t) {
                retry_at = None;
            }
            if bot.is_dead() {
                // a death drops the pause: the respawn starts over
                retry_at = None;
                fails = 0;
            }
        }
    }
}

/// How an attempt ended without an error.
enum Outcome {
    Ate,
    /// Nothing to eat after all (the state changed meanwhile).
    Skipped,
    /// A window opened before it could eat (not at low health): again once it is closed.
    Window,
    /// The health fell to the low mark while it waited for the controls: it asks again at
    /// once, at the urgent priority.
    Urgent,
}

/// The food an attempt eats, and the state before.
struct Plan {
    food: Food,
    /// The food level before.
    level: i32,
    /// How many of the food there were.
    count: i32,
}

/// An item, with a damage value where it tells items apart (1.8.9 / 1.12.2 fish, apples).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    id: i32,
    damage: Option<i16>,
}

impl Key {
    fn matches(self, s: &Stack) -> bool {
        s.id() == self.id && self.damage.is_none_or(|d| s.damage() == d) && s.count() > 0
    }

    /// The keys of a registry name in `version` (none when the version does not know it).
    fn of(version: GameVersion, name: &str) -> Option<Key> {
        let n = name.strip_prefix("minecraft:").unwrap_or(name);
        if let Some(id) = ghast_ext::item_id(version, n) {
            return Some(Key { id, damage: None });
        }
        let &(_, base, damage) = LEGACY_ALIASES.iter().find(|a| a.0 == n)?;
        ghast_ext::item_id(version, base).map(|id| Key {
            id,
            damage: Some(damage),
        })
    }
}

/// A food in the inventory.
#[derive(Debug, Clone, Copy)]
struct Food {
    index: usize,
    key: Key,
    points: i32,
    /// Kept for low health (and edible at a full food bar).
    reserved: bool,
}

/// The allow / deny lists resolved for one version.
#[derive(Debug, Default)]
struct Diet {
    deny: Vec<Key>,
    default_deny: Vec<Key>,
    reserved: Vec<Key>,
    allow: Vec<Key>,
}

impl Diet {
    fn new(cfg: &Config, version: GameVersion) -> Diet {
        let keys = |names: &mut dyn Iterator<Item = &str>| -> Vec<Key> {
            names.filter_map(|n| Key::of(version, n)).collect()
        };
        Diet {
            deny: keys(&mut cfg.deny.iter().map(String::as_str)),
            default_deny: keys(&mut DEFAULT_DENY.iter().copied()),
            reserved: keys(&mut RESERVED.iter().copied()),
            allow: keys(&mut cfg.allow.iter().map(String::as_str)),
        }
    }

    /// Adds the stack at `index` to `foods` unless it may not be eaten.
    fn push(&self, foods: &mut Vec<Food>, index: usize, s: &Stack, points: i32) {
        let any = |keys: &[Key]| keys.iter().any(|k| k.matches(s));
        if s.count() <= 0 || any(&self.deny) {
            return;
        }
        let allowed = any(&self.allow);
        if !allowed && any(&self.default_deny) {
            return;
        }
        foods.push(Food {
            index,
            key: Key {
                id: s.id(),
                damage: Some(s.damage()),
            },
            points,
            reserved: !allowed && any(&self.reserved),
        });
    }
}

impl Config {
    /// The decision over the foods it may eat (in index order).
    /// `regenerates`: a golden apple's effect still runs, a second one would add nothing.
    fn decide(
        &self,
        foods: &[Food],
        food: i32,
        health: f32,
        force: bool,
        regenerates: bool,
    ) -> Decision {
        if health <= 0.0 {
            return Decision::NotHungry;
        }
        let low = health <= self.low_health;
        let room = 20 - food;
        // reserved foods only at low health; at a full bar only they are edible
        let edible = |f: &&Food| (!f.reserved || (low && !regenerates)) && (room > 0 || f.reserved);
        let best = foods
            .iter()
            .filter(edible)
            .filter(|f| !f.reserved)
            .map(|f| f.points)
            .max();
        let has_reserved = low && foods.iter().filter(edible).any(|f| f.reserved);
        let hungry = (force && room > 0)
            || (low && (room > 0 || has_reserved))
            || match self.start_at {
                Some(n) => food <= n,
                None => food <= 14 || best.is_some_and(|p| p <= room),
            };
        if !hungry {
            return Decision::NotHungry;
        }
        // The best by `order`, on ties the lowest index (the hotbar first).
        let pick = |order: &dyn Fn(&Food) -> i32| {
            foods
                .iter()
                .filter(edible)
                .min_by_key(|f| (order(f), f.index))
        };
        let choice = if low && has_reserved {
            pick(&|f| i32::from(!f.reserved))
        } else if low {
            pick(&|f| -f.points)
        } else {
            // the most nourishing that fits, else the one that wastes least
            pick(&|f| {
                if f.points <= room {
                    -f.points
                } else {
                    f.points
                }
            })
        };
        match choice {
            Some(f) => Decision::Eat {
                index: f.index,
                urgent: low,
            },
            // the golden apples wait, they are not gone
            None if low && regenerates && foods.iter().any(|f| f.reserved) => Decision::NotHungry,
            None if room > 0 => Decision::NoFood,
            None => Decision::NotHungry,
        }
    }
}

/// The plugin's scan state (per session).
#[derive(Debug, Default)]
struct Scan {
    diet: Option<Diet>,
    foods: Vec<Food>,
}

#[cfg(test)]
mod tests {
    // The footing tests are per version (1.8 and 26.1 builds).
    #[allow(unused_imports)]
    use super::{Block, Footing, GameVersion, footing};

    /// The first raw state of `name` in `v` (the scan stops at 2^15 states).
    #[allow(dead_code)]
    fn state(v: GameVersion, name: &str) -> Block {
        (0..1 << 15)
            .map(|raw| Block::new(v, raw))
            .find(|b| b.name() == name)
            .unwrap_or_else(|| panic!("{name} not in {v:?}"))
    }

    #[cfg(feature = "v1_8")]
    #[test]
    fn footing_1_8() {
        let v = GameVersion::V1_8_9;
        assert_eq!(footing(state(v, "web")), Footing::Web);
        assert_eq!(footing(state(v, "ladder")), Footing::Unsteady);
        assert_eq!(footing(state(v, "water")), Footing::Unsteady);
        assert_eq!(footing(state(v, "tallgrass")), Footing::Clear);
    }

    #[cfg(feature = "v26_1")]
    #[test]
    fn footing_26_1() {
        let v = GameVersion::V26_1;
        assert_eq!(footing(state(v, "cobweb")), Footing::Web);
        assert_eq!(footing(state(v, "powder_snow")), Footing::Unsteady);
        assert_eq!(footing(state(v, "lava")), Footing::Unsteady);
        assert_eq!(footing(state(v, "short_grass")), Footing::Clear);
        // the worst block of the column wins: powder snow at the head over a web at the feet
        assert_eq!(Footing::Web.max(Footing::Unsteady), Footing::Unsteady);
        assert_eq!(Footing::Clear.max(Footing::Web), Footing::Web);
    }
}
