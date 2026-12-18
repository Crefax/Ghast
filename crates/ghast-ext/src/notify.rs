//! Waking a task from anywhere: [`Notify`], and the change watch ([`Bot::watch`]) that
//! raises it when something a plugin cares about changed (feature `plugins`).
//!
//! A plugin's service methods run on `Arc<Plugin>` from any task or thread, without a
//! [`Bot`] handle; a [`Notify`] kept in the plugin lets them wake its own task. The same
//! [`Notify`] collects the [`Changes`] the executor sees each tick for the kinds the task
//! watches, so one wait covers "a command came", "the inventory changed" and "n ticks
//! passed". Nothing is cloned per event, and nothing is done per tick while nobody watches.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll, Waker};

use ghast_client::TickContext;

use crate::Error;
use crate::executor::{Bot, Shared, WaitTicks, lock};

/// Kinds of change a task can wait for with a [`Notify`] (a small bit set).
///
/// ```
/// use ghast_ext::Changes;
///
/// let food = Changes::HEALTH | Changes::INVENTORY;
/// assert!(food.contains(Changes::HEALTH));
/// assert!(!food.intersects(Changes::WINDOW | Changes::NOTIFIED));
/// assert!(Changes::NONE.is_empty());
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Changes(u16);

impl Changes {
    /// Nothing. As the result of [`Notify::wait`]: its ticks passed.
    pub const NONE: Changes = Changes(0);
    /// Health, food or saturation changed. Raised on every change, also when they rise
    /// (healing, eating): a plugin that wants "hurt" keeps the last value and compares.
    pub const HEALTH: Changes = Changes(1);
    /// A slot of the player's inventory changed (a server update or a click's prediction).
    pub const INVENTORY: Changes = Changes(1 << 1);
    /// The selected hotbar slot changed (the bot's own change shows a tick later).
    pub const HELD_SLOT: Changes = Changes(1 << 2);
    /// A window opened or closed (a container, the inventory screen).
    pub const WINDOW: Changes = Changes(1 << 3);
    /// The player died.
    pub const DIED: Changes = Changes(1 << 4);
    /// The player respawned, changed dimension or joined (again, e.g. a proxy's server
    /// switch).
    pub const RESPAWNED: Changes = Changes(1 << 5);
    /// The game mode changed.
    pub const GAME_MODE: Changes = Changes(1 << 6);
    /// The player went to bed or woke up.
    pub const SLEEP: Changes = Changes(1 << 7);
    /// The server teleported (or set back) the player.
    pub const TELEPORT: Changes = Changes(1 << 8);
    /// [`Notify::notify`] was called.
    pub const NOTIFIED: Changes = Changes(1 << 9);
    /// Every kind.
    pub const ALL: Changes = Changes((1 << 10) - 1);

    /// Whether every kind of `other` is in `self`.
    #[must_use]
    pub const fn contains(self, other: Changes) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether `self` and `other` share a kind.
    #[must_use]
    pub const fn intersects(self, other: Changes) -> bool {
        self.0 & other.0 != 0
    }

    /// Whether no kind is set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for Changes {
    type Output = Changes;
    fn bitor(self, rhs: Changes) -> Changes {
        Changes(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Changes {
    fn bitor_assign(&mut self, rhs: Changes) {
        self.0 |= rhs.0;
    }
}

impl std::ops::BitAnd for Changes {
    type Output = Changes;
    fn bitand(self, rhs: Changes) -> Changes {
        Changes(self.0 & rhs.0)
    }
}

impl std::fmt::Debug for Changes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const NAMES: [&str; 10] = [
            "HEALTH",
            "INVENTORY",
            "HELD_SLOT",
            "WINDOW",
            "DIED",
            "RESPAWNED",
            "GAME_MODE",
            "SLEEP",
            "TELEPORT",
            "NOTIFIED",
        ];
        if self.is_empty() {
            return f.write_str("NONE");
        }
        let mut first = true;
        for (i, n) in NAMES.iter().enumerate() {
            if self.0 & (1 << i) != 0 {
                if !first {
                    f.write_str(" | ")?;
                }
                f.write_str(n)?;
                first = false;
            }
        }
        Ok(())
    }
}

/// The shared part of a [`Notify`].
#[derive(Debug, Default)]
pub(crate) struct Inner {
    /// Changes raised since the last take.
    bits: AtomicU16,
    /// The waiting task.
    waker: Mutex<Option<Waker>>,
}

impl Inner {
    pub(crate) fn raise(&self, c: Changes) {
        if c.is_empty() {
            return;
        }
        self.bits.fetch_or(c.0, Ordering::AcqRel);
        self.wake();
    }

    pub(crate) fn wake(&self) {
        if let Some(w) = lock(&self.waker).take() {
            w.wake();
        }
    }
}

/// Wakes a task from anywhere (another task, another thread, a plugin's service method,
/// [`crate::Plugin::after_tick`]), and collects the [`Changes`] the task watches
/// ([`Bot::watch`]). Cheap to clone: clones share the same state.
///
/// [`Notify::notify`] and the watched changes are remembered until the next
/// [`Notify::wait`] (or [`Notify::take`]), so nothing raised while the task was busy is lost.
/// One task should wait on a `Notify` at a time (a second waiter takes the first one's
/// place).
///
/// ```no_run
/// use std::sync::Arc;
/// use std::sync::atomic::{AtomicBool, Ordering};
/// use ghast_ext::{Bot, Changes, Error, Notify, Plugin};
///
/// #[derive(Default)]
/// struct Guard {
///     paused: AtomicBool,
///     wake: Notify,
/// }
///
/// impl Guard {
///     /// A service method: called from any task, it wakes the plugin's own task.
///     pub fn resume(&self) {
///         self.paused.store(false, Ordering::Relaxed);
///         self.wake.notify();
///     }
/// }
///
/// impl Plugin for Guard {
///     fn name(&self) -> &str {
///         "guard"
///     }
///
///     async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
///         bot.watch(&self.wake, Changes::HEALTH | Changes::INVENTORY);
///         loop {
///             // a command, a watched change, or a second passed; `?` ends the task with
///             // the session (Error::Disconnected, a normal end for a plugin)
///             let why = self.wake.wait(&bot, Some(20)).await?;
///             if bot.is_dead() || self.paused.load(Ordering::Relaxed) {
///                 continue;
///             }
///             if why.contains(Changes::HEALTH) && bot.health().health < 6.0 {
///                 bot.chat("help");
///             }
///         }
///     }
/// }
/// ```
#[derive(Clone, Debug, Default)]
pub struct Notify {
    inner: Arc<Inner>,
}

impl Notify {
    /// A new notify with nothing raised.
    ///
    /// ```
    /// let n = ghast_ext::Notify::new();
    /// assert!(n.take().is_empty());
    /// ```
    #[must_use]
    pub fn new() -> Notify {
        Notify::default()
    }

    /// Wakes the waiting task (its wait gives [`Changes::NOTIFIED`]); remembered when
    /// nobody waits now. Works from any thread, also outside a session.
    ///
    /// ```
    /// use ghast_ext::{Changes, Notify};
    /// let n = Notify::new();
    /// n.notify();
    /// assert_eq!(n.take(), Changes::NOTIFIED);
    /// ```
    pub fn notify(&self) {
        self.inner.raise(Changes::NOTIFIED);
    }

    /// The changes raised since the last wait or take, without waiting (they are cleared).
    ///
    /// ```
    /// let n = ghast_ext::Notify::new();
    /// n.notify();
    /// assert!(!n.take().is_empty());
    /// assert!(n.take().is_empty());
    /// ```
    pub fn take(&self) -> Changes {
        Changes(self.inner.bits.swap(0, Ordering::AcqRel))
    }

    /// Waits until something is raised ([`Notify::notify`], or a change watched with
    /// [`Bot::watch`]), or `ticks` ticks of `bot` passed (`None`: no limit), whichever comes
    /// first. Gives the changes raised (and clears them); `Ok(`[`Changes::NONE`]`)` means the
    /// ticks passed. Something raised before the wait returns at once.
    ///
    /// Fails with [`Error::Disconnected`] once `bot`'s session has ended (at once when it
    /// already had, even with changes raised), so a loop around the wait ends with `?` instead
    /// of spinning; for a plugin's [`crate::Plugin::run`] that error is a normal end.
    ///
    /// A `Notify` is for one waiting task: the changes are taken by the wait that returns,
    /// and a second task waiting on the same `Notify` (or a clone) takes the first one's
    /// place, which is then not woken. Give each waiting task its own `Notify`.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot, wake: ghast_ext::Notify) -> Result<(), ghast_ext::Error> {
    /// let why = wake.wait(&bot, Some(40)).await?;
    /// if why.is_empty() {
    ///     // two seconds passed
    /// }
    /// # Ok(()) }
    /// ```
    pub fn wait(&self, bot: &Bot, ticks: Option<u64>) -> Notified {
        let session = bot.lock().session;
        Notified {
            inner: self.inner.clone(),
            bot: bot.clone(),
            session,
            timer: ticks.map(|n| bot.wait_ticks(n)),
            registered: false,
        }
    }
}

/// The future of [`Notify::wait`].
#[must_use = "futures do nothing unless awaited"]
pub struct Notified {
    inner: Arc<Inner>,
    bot: Bot,
    session: u64,
    timer: Option<WaitTicks>,
    /// Without a timer: known to the session (woken when it ends).
    registered: bool,
}

impl std::fmt::Debug for Notified {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notified")
            .field("timer", &self.timer.is_some())
            .finish_non_exhaustive()
    }
}

impl Future for Notified {
    type Output = Result<Changes, Error>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<Changes, Error>> {
        let this = &mut *self;
        let taken = |inner: &Inner| Changes(inner.bits.swap(0, Ordering::AcqRel));
        {
            // The session's end first: a loop around the wait must end even while something
            // keeps raising changes (they stay raised).
            let mut s = this.bot.lock();
            if s.closed.is_some() || s.session != this.session {
                return Poll::Ready(Err(Error::Disconnected));
            }
            if this.timer.is_none() && !this.registered {
                // the session's end must wake a wait without a limit
                this.registered = true;
                s.watch(&this.inner, None);
            }
        }
        let c = taken(&this.inner);
        if !c.is_empty() {
            return Poll::Ready(Ok(c));
        }
        *lock(&this.inner.waker) = Some(cx.waker().clone());
        // raised between the first look and the waker
        let c = taken(&this.inner);
        if !c.is_empty() {
            return Poll::Ready(Ok(c));
        }
        if let Some(t) = &mut this.timer
            && Pin::new(t).poll(cx).is_ready()
        {
            // the timer also ends with the session
            let s = this.bot.lock();
            if s.closed.is_some() || s.session != this.session {
                return Poll::Ready(Err(Error::Disconnected));
            }
            return Poll::Ready(Ok(Changes::NONE));
        }
        Poll::Pending
    }
}

impl Bot {
    /// Raises `changes` on `notify` whenever the executor sees one of them in a tick (at the
    /// start of the tick, before the tasks run), for the rest of the session; again with the
    /// same `notify` replaces the kinds, [`Changes::NONE`] stops. Nothing is copied per event,
    /// and a tick costs nothing extra while no watch is set.
    ///
    /// Set it at the start of each session (in [`crate::Plugin::run`]): a new session starts
    /// without watches.
    ///
    /// ```no_run
    /// use ghast_ext::{Changes, Notify};
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let wake = Notify::new();
    /// bot.watch(&wake, Changes::WINDOW | Changes::DIED);
    /// let why = wake.wait(&bot, None).await?; // until a window opens or closes, or a death
    /// if why.contains(Changes::WINDOW) && bot.open_window().is_some() { /* a chest opened */ }
    /// # Ok(()) }
    /// ```
    pub fn watch(&self, notify: &Notify, changes: Changes) {
        let mut s = self.lock();
        if s.closed.is_some() {
            return;
        }
        s.watch(&notify.inner, Some(changes));
    }
}

/// The watches of a session (in the executor's shared state).
#[derive(Default)]
pub(crate) struct Watches {
    list: Vec<(Weak<Inner>, Changes)>,
    /// The held slot and the open window at the start of the last tick.
    held_slot: u8,
    open_window: Option<i32>,
    gui_open: bool,
}

impl Watches {
    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Wakes every waiter (the session ended) and forgets the watches.
    pub(crate) fn close(&mut self) {
        for (w, _) in self.list.drain(..) {
            if let Some(i) = w.upgrade() {
                i.wake();
            }
        }
    }

    /// The tick's changes, raised on the watches that want them (at the start of a tick).
    pub(crate) fn tick(&mut self, ctx: &TickContext<'_>) {
        let ev = ctx.events();
        let mut c = Changes::NONE;
        if ev.health_changed {
            c |= Changes::HEALTH;
        }
        if ev.inventory.player_changed || ev.inventory.player_synced {
            c |= Changes::INVENTORY;
        }
        let slot = ctx.held_slot();
        if slot != self.held_slot {
            self.held_slot = slot;
            c |= Changes::HELD_SLOT;
        }
        let (window, gui) = (ctx.open_window(), ctx.inventory().gui_open());
        if ev.inventory.opened.is_some()
            || ev.inventory.closed
            || window != self.open_window
            || gui != self.gui_open
        {
            self.open_window = window;
            self.gui_open = gui;
            c |= Changes::WINDOW;
        }
        if ev.died {
            c |= Changes::DIED;
        }
        if ev.respawned || ev.joined {
            c |= Changes::RESPAWNED;
        }
        if ev.game_mode_changed {
            c |= Changes::GAME_MODE;
        }
        if !ev.sleep().is_empty() {
            c |= Changes::SLEEP;
        }
        if !ev.teleports.is_empty() {
            c |= Changes::TELEPORT;
        }
        if c.is_empty() {
            return;
        }
        self.list.retain(|(w, mask)| {
            let Some(i) = w.upgrade() else { return false };
            i.raise(c & *mask);
            true
        });
    }

    /// Remembers the state the next tick compares with (a watch set now starts from it).
    fn baseline(&mut self, s: &crate::executor::Snapshot) {
        self.held_slot = s.held_slot;
        self.open_window = s.open_window;
        self.gui_open = s.gui_open;
    }
}

impl Shared {
    /// Sets `inner`'s watched kinds (`None`: keeps them, adds the entry if missing).
    fn watch(&mut self, inner: &Arc<Inner>, changes: Option<Changes>) {
        let first = self.watches.is_empty();
        let list = &mut self.watches.list;
        list.retain(|(w, _)| w.strong_count() > 0);
        match list
            .iter_mut()
            .find(|(w, _)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(inner)))
        {
            Some((_, m)) => {
                if let Some(c) = changes {
                    *m = c;
                }
            }
            None => list.push((Arc::downgrade(inner), changes.unwrap_or(Changes::NONE))),
        }
        if first {
            self.watches.baseline(&self.snap);
        }
    }
}
