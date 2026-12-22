//! Plugins: reusable parts of a bot (auto-eat, a viewer, a guard) installed next to the main
//! task with [`crate::Ext::plugin`].
//!
//! A plugin is a value implementing [`Plugin`]. Each session it gets its own task
//! ([`Plugin::run`]) with a [`Bot`] handle of its own owner, so its leases ([`Bot::acquire`])
//! are arbitrated against the main task's and the other plugins'. Its `pub` methods are its
//! service: other code finds it with [`Bot::get`]. Plugins talk to each other with typed
//! events ([`Bot::emit`], [`Bot::subscribe`]).
//!
//! Compiled with the feature `plugins` only; without it a stub in `lib.rs` keeps the
//! executor's hooks (all no-ops).

use std::any::{Any, TypeId};
use std::borrow::Cow;
use std::collections::VecDeque;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll, Waker};

use ghast_client::dialog::{Dialog, DialogAnswer};
use ghast_client::{GameVersion, Interests, TickView};

use crate::Error;
use crate::control::{OwnerId, Priority};
use crate::executor::{Bot, JoinHandle, lock, panic_message};

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// A part of a bot that runs next to the main task: its own task every session, its own
/// leases, an optional observer hook, and `pub` methods other code reaches with [`Bot::get`].
///
/// Every method but [`Plugin::name`] has a default, so new methods can be added later
/// without breaking plugins. The plugin value is shared (`Arc`) between its task, the
/// executor and [`Bot::get`] callers: keep mutable state behind a `Mutex` or atomics.
///
/// A plugin whose task returns an error or panics is logged; its tasks are dropped, its
/// leases released, the keys it pressed let go and the container it opened closed, and the
/// rest of the bot goes on. [`Error::Disconnected`] is not a failure:
/// a task that returns it (e.g. through `?` on a helper or a [`crate::Notify::wait`] once the
/// session ended) has ended normally, like one that returns `Ok(())`. Plugins never keep a
/// session alive after the main task with [`crate::WhenDone::Disconnect`]; with
/// [`crate::WhenDone::Stay`] their tasks count as running tasks.
///
/// ```no_run
/// use std::sync::Arc;
/// use std::sync::atomic::{AtomicU32, Ordering};
/// use ghast_client::Interests;
/// use ghast_ext::{Bot, Error, Event, Plugin};
///
/// /// Counts chat lines; other code reads the count with `bot.get::<ChatCounter>()`.
/// #[derive(Default)]
/// struct ChatCounter(AtomicU32);
///
/// impl ChatCounter {
///     pub fn count(&self) -> u32 {
///         self.0.load(Ordering::Relaxed)
///     }
/// }
///
/// impl Plugin for ChatCounter {
///     fn name(&self) -> &str {
///         "chat-counter"
///     }
///
///     fn interests(&self) -> Interests {
///         Interests::CHAT
///     }
///
///     async fn run(self: Arc<Self>, bot: Bot) -> Result<(), Error> {
///         let mut events = bot.events();
///         while let Some(ev) = events.recv().await {
///             if let Event::Chat(_) = ev {
///                 self.0.fetch_add(1, Ordering::Relaxed);
///             }
///         }
///         Ok(())
///     }
/// }
///
/// let ext = ghast_ext::Ext::new(|bot| async move {
///     bot.wait_ticks(200).await;
///     let n = bot.get::<ChatCounter>().map_or(0, |c| c.count());
///     bot.chat(format!("{n} lines in 10 s"));
///     Ok(())
/// })
/// .plugin(ChatCounter::default());
/// ```
pub trait Plugin: Send + Sync + 'static {
    /// Name for logs and error messages.
    fn name(&self) -> &str;

    /// Packet groups the plugin needs (joined with the bot's [`crate::Ext::interests`]; read
    /// every tick). Default: none.
    fn interests(&self) -> Interests {
        Interests::NONE
    }

    /// Clientbound play packet ids to copy undecoded (joined with the others'; see
    /// [`crate::Ext::raw_packet_ids`]). Default: none.
    fn raw_packets(&self, version: GameVersion) -> Cow<'static, [i32]> {
        let _ = version;
        Cow::Borrowed(&[])
    }

    /// The priority of the plugin's leases (default [`Priority::NORMAL`]; one lease can use
    /// another through [`Bot::with_priority`]). Read at the start of each session.
    fn priority(&self) -> Priority {
        Priority::NORMAL
    }

    /// Checks that what the plugin needs is installed (before each session, and with
    /// [`crate::Ext::check_plugins`]). An error ends the session at its first tick, before the
    /// main task runs. Default: nothing needed.
    ///
    /// ```no_run
    /// # use ghast_ext::{CheckError, Installed, Plugin};
    /// # struct Pathing; impl Plugin for Pathing { fn name(&self) -> &str { "pathing" } }
    /// struct Guard {
    ///     radius: f64,
    /// }
    /// impl Plugin for Guard {
    ///     fn name(&self) -> &str {
    ///         "guard"
    ///     }
    ///     fn check(&self, installed: &Installed<'_>) -> Result<(), CheckError> {
    ///         installed.require::<Pathing>()?;
    ///         if self.radius <= 0.0 {
    ///             return Err(CheckError::other("the radius must be positive"));
    ///         }
    ///         Ok(())
    ///     }
    /// }
    /// ```
    fn check(&self, installed: &Installed<'_>) -> Result<(), CheckError> {
        let _ = installed;
        Ok(())
    }

    /// The plugin's task, started once per session (again after a reconnect) before the main
    /// task, polled by the same executor inside the ticks. An `async fn` in the impl works
    /// when its future is `Send` (it holds no `MutexGuard`, `Rc` or other non-`Send` value
    /// across an `.await`); otherwise the compiler reports that the future returned by `run`
    /// "cannot be sent between threads safely", pointing at the value held across the await.
    /// Default: returns at once (a plugin that only observes or only offers methods).
    fn run(self: Arc<Self>, bot: Bot) -> impl Future<Output = Result<(), Error>> + Send {
        let _ = bot;
        async { Ok(()) }
    }

    /// Called after every tick's movement step with a read-only view (see
    /// [`ghast_client::Behavior::after_tick`]). A panic here is logged and turns this hook off
    /// for the rest of the session. Default: nothing.
    fn after_tick(&self, view: &TickView<'_>) {
        let _ = view;
    }

    /// 26.1+: a dialog in the configuration state (see
    /// [`ghast_client::Behavior::configuration_dialog`]); the first plugin that answers wins.
    /// Needs [`Interests::DIALOGS`]. Default: `None`.
    fn configuration_dialog(&self, dialog: &Dialog) -> Option<DialogAnswer> {
        let _ = dialog;
        None
    }

    /// Called once when the session ends (after the tasks were dropped). Default: nothing.
    fn stop(&self, reason: &str) {
        let _ = reason;
    }
}

/// [`Plugin`] behind a pointer (its `run` boxed).
pub(crate) trait DynPlugin: Send + Sync {
    fn name(&self) -> &str;
    fn interests(&self) -> Interests;
    fn raw_packets(&self, version: GameVersion) -> Cow<'static, [i32]>;
    fn priority(&self) -> Priority;
    fn check(&self, installed: &Installed<'_>) -> Result<(), CheckError>;
    fn run_boxed(self: Arc<Self>, bot: Bot) -> BoxFuture<Result<(), Error>>;
    fn after_tick(&self, view: &TickView<'_>);
    fn configuration_dialog(&self, dialog: &Dialog) -> Option<DialogAnswer>;
    fn stop(&self, reason: &str);
    fn plugin_type(&self) -> TypeId;
}

impl<P: Plugin> DynPlugin for P {
    fn name(&self) -> &str {
        Plugin::name(self)
    }
    fn interests(&self) -> Interests {
        Plugin::interests(self)
    }
    fn raw_packets(&self, version: GameVersion) -> Cow<'static, [i32]> {
        Plugin::raw_packets(self, version)
    }
    fn priority(&self) -> Priority {
        Plugin::priority(self)
    }
    fn check(&self, installed: &Installed<'_>) -> Result<(), CheckError> {
        Plugin::check(self, installed)
    }
    fn run_boxed(self: Arc<Self>, bot: Bot) -> BoxFuture<Result<(), Error>> {
        Box::pin(Plugin::run(self, bot))
    }
    fn after_tick(&self, view: &TickView<'_>) {
        Plugin::after_tick(self, view);
    }
    fn configuration_dialog(&self, dialog: &Dialog) -> Option<DialogAnswer> {
        Plugin::configuration_dialog(self, dialog)
    }
    fn stop(&self, reason: &str) {
        Plugin::stop(self, reason);
    }
    fn plugin_type(&self) -> TypeId {
        TypeId::of::<P>()
    }
}

/// An installed plugin.
pub(crate) struct Hosted {
    plugin: Arc<dyn DynPlugin>,
    owner: OwnerId,
    /// This session's task.
    run: Option<JoinHandle<Result<(), Error>>>,
    /// `after_tick` panicked this session.
    hook_off: bool,
}

/// The plugins installed in an [`crate::Ext`] (empty: no cost anywhere).
#[derive(Default)]
pub(crate) struct Plugins {
    list: Vec<Hosted>,
    /// Problems found while installing (a plugin installed twice).
    errors: Vec<String>,
}

/// Why a plugin cannot run ([`Plugin::check`]): the session ends with [`Error::Plugin`]
/// naming the plugin and this.
///
/// ```
/// use ghast_ext::CheckError;
/// let e = CheckError::other("the radius must be positive");
/// assert_eq!(e.to_string(), "the radius must be positive");
/// assert!(CheckError::Missing("my::Pathing").to_string().contains("my::Pathing"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CheckError {
    /// A plugin it needs is not installed (its type name; [`Installed::require`]).
    Missing(&'static str),
    /// Anything else, in words (a bad setting, a missing resource).
    Other(String),
}

impl CheckError {
    /// [`CheckError::Other`] with `message`.
    ///
    /// ```
    /// let e = ghast_ext::CheckError::other(format!("{} slots needed", 3));
    /// ```
    #[must_use]
    pub fn other(message: impl Into<String>) -> CheckError {
        CheckError::Other(message.into())
    }
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckError::Missing(name) => write!(f, "needs the plugin {name} (not installed)"),
            CheckError::Other(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for CheckError {}

/// The installed plugins, as [`Plugin::check`] sees them.
pub struct Installed<'a> {
    list: &'a [Hosted],
}

impl std::fmt::Debug for Installed<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.names()).finish()
    }
}

impl Installed<'_> {
    /// Whether a plugin of type `P` is installed.
    ///
    /// ```no_run
    /// # fn f(installed: &ghast_ext::Installed<'_>) {
    /// # struct Viewer; impl ghast_ext::Plugin for Viewer { fn name(&self) -> &str { "v" } }
    /// let shown = installed.has::<Viewer>();
    /// # }
    /// ```
    #[must_use]
    pub fn has<P: Plugin>(&self) -> bool {
        self.list
            .iter()
            .any(|h| h.plugin.plugin_type() == TypeId::of::<P>())
    }

    /// `Ok` when a plugin of type `P` is installed, otherwise [`CheckError::Missing`] naming
    /// it.
    ///
    /// ```no_run
    /// # fn f(installed: &ghast_ext::Installed<'_>) -> Result<(), ghast_ext::CheckError> {
    /// # struct Pathing; impl ghast_ext::Plugin for Pathing { fn name(&self) -> &str { "p" } }
    /// installed.require::<Pathing>()?;
    /// # Ok(()) }
    /// ```
    pub fn require<P: Plugin>(&self) -> Result<(), CheckError> {
        if self.has::<P>() {
            Ok(())
        } else {
            Err(CheckError::Missing(std::any::type_name::<P>()))
        }
    }

    /// The names of the installed plugins, in install order.
    ///
    /// ```no_run
    /// # fn f(installed: &ghast_ext::Installed<'_>) {
    /// let all: Vec<&str> = installed.names().collect();
    /// # }
    /// ```
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.list.iter().map(|h| h.plugin.name())
    }
}

impl Plugins {
    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Installs `p` (owner ids 1, 2, ... in install order) and registers it for [`Bot::get`].
    pub(crate) fn add<P: Plugin>(&mut self, p: P, bot: &Bot) {
        let p = Arc::new(p);
        if self
            .list
            .iter()
            .any(|h| h.plugin.plugin_type() == TypeId::of::<P>())
        {
            self.errors.push(format!(
                "the plugin {} is installed twice",
                Plugin::name(&*p)
            ));
            return;
        }
        let owner = OwnerId::try_from(self.list.len() + 1).unwrap_or(OwnerId::MAX);
        let mut s = bot.lock();
        s.registry
            .push((TypeId::of::<P>(), p.clone() as Arc<dyn Any + Send + Sync>));
        s.owner_names.push(Plugin::name(&*p).to_owned());
        drop(s);
        self.list.push(Hosted {
            plugin: p,
            owner,
            run: None,
            hook_off: false,
        });
    }

    /// Install problems and failed dependency checks.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let mut problems = self.errors.clone();
        let installed = Installed { list: &self.list };
        for h in &self.list {
            match catch_unwind(AssertUnwindSafe(|| h.plugin.check(&installed))) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => problems.push(format!("{}: {e}", h.plugin.name())),
                Err(p) => problems.push(format!(
                    "{}: its check panicked: {}",
                    h.plugin.name(),
                    panic_message(&*p)
                )),
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::Plugin(problems.join("; ")))
        }
    }

    /// Starts every plugin's task for a new session (before the main task).
    pub(crate) fn start(&mut self, main: &Bot) {
        for h in &mut self.list {
            h.hook_off = false;
            let priority = match catch_unwind(AssertUnwindSafe(|| h.plugin.priority())) {
                Ok(p) => p,
                Err(_) => Priority::NORMAL,
            };
            let bot = main.as_owner(h.owner, priority);
            let plugin = h.plugin.clone();
            let fut = match catch_unwind(AssertUnwindSafe(|| plugin.run_boxed(bot.clone()))) {
                Ok(f) => f,
                Err(p) => {
                    let msg = panic_message(&*p);
                    Box::pin(async move { Err(Error::Panicked(msg)) })
                }
            };
            h.run = Some(bot.spawn(fut));
        }
    }

    /// Plugins whose task ended with an error this tick (owner, name, error); a finished task
    /// is forgotten.
    pub(crate) fn finished(&mut self) -> Vec<(OwnerId, String, Error)> {
        let mut out = Vec::new();
        for h in &mut self.list {
            if !h.run.as_ref().is_some_and(JoinHandle::is_finished) {
                continue;
            }
            let r = h.run.take().and_then(|j| j.take_result());
            match r {
                Some(Ok(Ok(()))) => {
                    log::debug!("plugin {} finished its task", h.plugin.name());
                }
                // The session ended under the task (a `?` on a wait or a helper): a normal end.
                Some(Ok(Err(Error::Disconnected)) | Err(Error::Disconnected)) => {
                    log::debug!("plugin {} ended with the session", h.plugin.name());
                }
                Some(Ok(Err(e)) | Err(e)) => {
                    out.push((h.owner, h.plugin.name().to_owned(), e));
                }
                None => {}
            }
        }
        out
    }

    /// The union of the plugins' interests.
    pub(crate) fn interests(&self) -> Interests {
        let mut i = Interests::NONE;
        for h in &self.list {
            if let Ok(x) = catch_unwind(AssertUnwindSafe(|| h.plugin.interests())) {
                i |= x;
            }
        }
        i
    }

    /// `base` joined with the plugins' raw packet ids (no allocation when only one list is
    /// not empty).
    pub(crate) fn raw_packets(
        &self,
        version: GameVersion,
        base: Cow<'static, [i32]>,
    ) -> Cow<'static, [i32]> {
        let mut out = base;
        for h in &self.list {
            let Ok(ids) = catch_unwind(AssertUnwindSafe(|| h.plugin.raw_packets(version))) else {
                continue;
            };
            if ids.is_empty() {
                continue;
            }
            if out.is_empty() {
                out = ids;
                continue;
            }
            let mut all = out.into_owned();
            all.extend_from_slice(&ids);
            all.sort_unstable();
            all.dedup();
            out = Cow::Owned(all);
        }
        out
    }

    pub(crate) fn after_tick(&mut self, view: &TickView<'_>) {
        for h in &mut self.list {
            if h.hook_off {
                continue;
            }
            if let Err(p) = catch_unwind(AssertUnwindSafe(|| h.plugin.after_tick(view))) {
                log::error!(
                    "plugin {}: after_tick panicked: {} (off for this session)",
                    h.plugin.name(),
                    panic_message(&*p)
                );
                h.hook_off = true;
            }
        }
    }

    pub(crate) fn configuration_dialog(&self, dialog: &Dialog) -> Option<DialogAnswer> {
        for h in &self.list {
            match catch_unwind(AssertUnwindSafe(|| h.plugin.configuration_dialog(dialog))) {
                Ok(Some(a)) => return Some(a),
                Ok(None) => {}
                Err(p) => log::error!(
                    "plugin {}: configuration_dialog panicked: {}",
                    h.plugin.name(),
                    panic_message(&*p)
                ),
            }
        }
        None
    }

    /// The session ended: tasks are gone; every plugin hears it.
    pub(crate) fn stop(&mut self, reason: &str) {
        for h in &mut self.list {
            h.run = None;
            if let Err(p) = catch_unwind(AssertUnwindSafe(|| h.plugin.stop(reason))) {
                log::error!(
                    "plugin {}: stop panicked: {}",
                    h.plugin.name(),
                    panic_message(&*p)
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// lookup and typed events

/// A typed subscription's queue, erased in the shared state.
pub(crate) trait TypedSub: Send + Sync {
    fn wake(&self);
    fn as_any(&self) -> &(dyn Any + Send + Sync);
}

struct Queue<T> {
    items: VecDeque<T>,
    waker: Option<Waker>,
}

impl<T: Send + 'static> TypedSub for Mutex<Queue<T>> {
    fn wake(&self) {
        if let Some(w) = lock(self).waker.take() {
            w.wake();
        }
    }

    fn as_any(&self) -> &(dyn Any + Send + Sync) {
        self
    }
}

/// A typed event subscription ([`Bot::subscribe`]): values emitted from now on, buffered
/// until read. Dropping it unsubscribes.
pub struct Subscription<T> {
    bot: Bot,
    session: u64,
    state: Arc<Mutex<Queue<T>>>,
}

impl<T> std::fmt::Debug for Subscription<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subscription")
            .field("type", &std::any::type_name::<T>())
            .field("buffered", &lock(&self.state).items.len())
            .finish()
    }
}

impl<T: Send + 'static> Subscription<T> {
    /// The next value; `None` once the session ended.
    ///
    /// ```no_run
    /// # #[derive(Clone)] struct Ate;
    /// # async fn f(bot: ghast_ext::Bot) {
    /// let mut ate = bot.subscribe::<Ate>();
    /// while let Some(Ate) = ate.recv().await { /* ... */ }
    /// # }
    /// ```
    pub fn recv(&mut self) -> NextValue<'_, T> {
        NextValue { sub: self }
    }

    /// A value that is already buffered, without waiting.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) {
    /// let mut words = bot.subscribe::<String>();
    /// while let Some(w) = words.try_next() { println!("{w}"); }
    /// # }
    /// ```
    pub fn try_next(&mut self) -> Option<T> {
        lock(&self.state).items.pop_front()
    }
}

#[cfg(test)]
impl<T> Subscription<T> {
    /// Runs `f` with the queue locked, as a poll holds it (tests of the lock order).
    pub(crate) fn with_queue_locked<R>(&self, f: impl FnOnce() -> R) -> R {
        let _q = lock(&self.state);
        f()
    }
}

/// The future of [`Subscription::recv`].
#[must_use = "futures do nothing unless awaited"]
pub struct NextValue<'a, T> {
    sub: &'a mut Subscription<T>,
}

impl<T> std::fmt::Debug for NextValue<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NextValue").finish_non_exhaustive()
    }
}

impl<T: Send + 'static> Future for NextValue<'_, T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
        let sub = &*self.sub;
        let mut q = lock(&sub.state);
        if let Some(v) = q.items.pop_front() {
            return Poll::Ready(Some(v));
        }
        let s = sub.bot.lock();
        if s.closed.is_some() || s.session != sub.session {
            return Poll::Ready(None);
        }
        q.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl Bot {
    /// The installed plugin of type `P` (its `pub` methods are its service), or `None`.
    ///
    /// ```no_run
    /// # struct AutoEat; impl ghast_ext::Plugin for AutoEat { fn name(&self) -> &str { "e" } }
    /// # impl AutoEat { fn pause(&self) {} }
    /// # fn f(bot: ghast_ext::Bot) {
    /// if let Some(eat) = bot.get::<AutoEat>() {
    ///     eat.pause();
    /// }
    /// # }
    /// ```
    #[cfg(feature = "plugins")]
    #[must_use]
    pub fn get<P: Plugin>(&self) -> Option<Arc<P>> {
        let s = self.lock();
        let any = s
            .registry
            .iter()
            .find(|(t, _)| *t == TypeId::of::<P>())?
            .1
            .clone();
        drop(s);
        any.downcast::<P>().ok()
    }

    /// Sends `value` to every [`Bot::subscribe`]`::<T>()` subscription of this bot (of any
    /// owner), in emit order. Nobody subscribed: dropped.
    ///
    /// ```no_run
    /// #[derive(Clone, Debug)]
    /// struct Ate { food: i32 }
    /// # fn f(bot: ghast_ext::Bot) {
    /// bot.emit(Ate { food: 20 });
    /// # }
    /// ```
    #[cfg(feature = "plugins")]
    pub fn emit<T: Clone + Send + 'static>(&self, value: T) {
        let mut s = self.lock();
        s.typed.retain(|(_, w)| w.strong_count() > 0);
        let subs: Vec<Arc<dyn TypedSub>> = s
            .typed
            .iter()
            .filter(|(t, _)| *t == TypeId::of::<T>())
            .filter_map(|(_, w)| w.upgrade())
            .collect();
        drop(s);
        for sub in subs {
            if let Some(q) = sub.as_any().downcast_ref::<Mutex<Queue<T>>>() {
                let mut q = lock(q);
                q.items.push_back(value.clone());
                if let Some(w) = q.waker.take() {
                    w.wake();
                }
            }
        }
    }

    /// Subscribes to the values of type `T` that [`Bot::emit`] sends from now on (buffered
    /// until read; ends with the session).
    ///
    /// ```no_run
    /// #[derive(Clone, Debug)]
    /// struct Ate { food: i32 }
    /// # async fn f(bot: ghast_ext::Bot) {
    /// let mut ate = bot.subscribe::<Ate>();
    /// while let Some(a) = ate.recv().await {
    ///     println!("ate, food {}", a.food);
    /// }
    /// # }
    /// ```
    #[cfg(feature = "plugins")]
    #[must_use]
    pub fn subscribe<T: Clone + Send + 'static>(&self) -> Subscription<T> {
        let state = Arc::new(Mutex::new(Queue {
            items: VecDeque::new(),
            waker: None,
        }));
        let erased: Arc<dyn TypedSub> = state.clone();
        let mut s = self.lock();
        s.typed.push((TypeId::of::<T>(), Arc::downgrade(&erased)));
        Subscription {
            bot: self.clone(),
            session: s.session,
            state,
        }
    }
}

/// The session ended: forgets every typed subscription (an [`Bot::emit`] reaches none of
/// them any more) and returns the live ones, to be woken with [`wake_all`] after the shared
/// state's lock is released (a subscription's poll locks its queue, then the shared state).
pub(crate) fn take_typed(typed: &mut Vec<(TypeId, Weak<dyn TypedSub>)>) -> Vec<Arc<dyn TypedSub>> {
    typed.drain(..).filter_map(|(_, w)| w.upgrade()).collect()
}

/// Wakes the subscriptions of an ended session (they answer `None`).
pub(crate) fn wake_all(subs: Vec<Arc<dyn TypedSub>>) {
    for s in subs {
        s.wake();
    }
}
