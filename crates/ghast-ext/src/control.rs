//! Control leases: which owner (the main task or one plugin) may drive which part of the
//! player at a time.
//!
//! The arbitration itself ([`Arbiter`]) is a plain data structure without async and without
//! the tick context, so it is tested on its own (also with a randomized invariant test). The
//! futures and the guard ([`Acquire`], [`Lease`], [`Checkpoint`]) sit on top of it and live in
//! the executor's shared state.
//!
//! Rules (one owner = the main task or one plugin; a [`Bot`] handle carries its owner, so
//! clones and [`Bot::spawn`] inherit it):
//!
//! - leases only arbitrate *between* owners; inside one owner leases nest freely: an owner
//!   that holds every control it asks for gets the nested lease at once, even while other
//!   owners wait;
//! - a lease is granted with all its controls at once or not at all;
//! - waiters are served in order: an owner's waiters sort by the key its waiting episode
//!   got when it started to wait (the priority of its first waiter, higher first, then that
//!   waiter's arrival), then by their own priority and arrival. A waiter reserves its
//!   controls: a later waiter that shares one is not served before it, even if its own
//!   controls are free;
//! - controls change owner only when their holder lets go: it drops the lease, it yields at
//!   a checkpoint it calls safe after it was asked to, or an ask that may force is
//!   [`crate::Ext::yield_limit`] ticks (default 40) old. Nothing is ever taken at once;
//! - a waiter of a higher priority than a holder asks it to yield. Only an
//!   [`Priority::URGENT`] waiter's ask may force; a holder that never reaches a safe
//!   checkpoint is interrupted by nothing else;
//! - deadlock rule: a holder whose owner waits itself (it holds controls and waits for more)
//!   is asked by every waiter whose owner started waiting earlier (in the order above),
//!   whatever the priorities, and that ask may force. A hold-and-wait cycle therefore ends
//!   at the latest `yield_limit` ticks after it formed, at once when the later owner reaches
//!   a safe checkpoint. A helper that finds it needs more controls passes a safe checkpoint
//!   first when nothing is half done, so in the usual case nothing is forced;
//! - a checkpoint speaks for its owner: yielding gives away every lease of the owner that
//!   shares a control with the yielding one (also one of another task of the same owner);
//! - a lease that lost its controls refuses every closure until its holder called a
//!   checkpoint ([`Resume::Regained`]); the hand-over releases the keys and buttons of the
//!   moved controls;
//! - a grant releases the keys / buttons of a control another owner wrote last, also
//!   without a lease (a fire-and-forget call or a raw closure; with plugins, raw closures
//!   are watched for what they change), so the new owner starts with them released. That
//!   owner's latest fire-and-forget values of the control come back once it is free again,
//!   unless the owner took it itself or set other values meanwhile;
//! - dropping a lease leaves the keys as they are (an owner releases its own).

#![cfg_attr(
    not(feature = "plugins"),
    allow(unreachable_pub, unnameable_types, dead_code)
)]

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll};

use ghast_client::{Buttons, Controls, TickContext};

use crate::Error;
use crate::executor::{Bot, Mark, Shared, lock};

// ---------------------------------------------------------------------------------------------
// public value types

/// A set of player controls a [`Lease`] can hold (a small bit set).
///
/// ```
/// # #[cfg(feature = "plugins")] {
/// use ghast_ext::Control;
///
/// let walk = Control::MOVE | Control::LOOK;
/// assert!(walk.contains(Control::LOOK));
/// assert!(!walk.intersects(Control::HANDS | Control::WINDOW));
/// assert_eq!(walk | Control::HANDS | Control::WINDOW, Control::ALL);
/// # }
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Control(u8);

impl Control {
    /// No control.
    pub const NONE: Control = Control(0);
    /// The movement keys (walk, jump, sneak, sprint).
    pub const MOVE: Control = Control(1);
    /// The aim (yaw and pitch).
    pub const LOOK: Control = Control(2);
    /// The hands: mouse buttons, the held slot, swings, using items, digging and placing.
    pub const HANDS: Control = Control(4);
    /// Inventory windows: clicks, opening and closing containers.
    ///
    /// An owner that got WINDOW from another owner (by force, or as an urgent owner while
    /// a container was open) may find the other owner's stack on the cursor: it empties the
    /// cursor ([`Bot::stow_cursor`]) before it closes a window, or the game throws the stack
    /// on the ground.
    pub const WINDOW: Control = Control(8);
    /// All four.
    pub const ALL: Control = Control(15);

    /// Whether every control of `other` is in `self`.
    #[must_use]
    pub const fn contains(self, other: Control) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether `self` and `other` share a control.
    #[must_use]
    pub const fn intersects(self, other: Control) -> bool {
        self.0 & other.0 != 0
    }

    /// Whether the set is empty.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The controls of `self` that are not in `other`.
    #[must_use]
    pub const fn without(self, other: Control) -> Control {
        Control(self.0 & !other.0)
    }

    /// The single-control bits (index 0..4).
    fn bits(self) -> impl Iterator<Item = usize> {
        (0..4).filter(move |i| self.0 & (1 << i) != 0)
    }
}

impl std::ops::BitOr for Control {
    type Output = Control;
    fn bitor(self, rhs: Control) -> Control {
        Control(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Control {
    fn bitor_assign(&mut self, rhs: Control) {
        self.0 |= rhs.0;
    }
}

impl std::ops::BitAnd for Control {
    type Output = Control;
    fn bitand(self, rhs: Control) -> Control {
        Control(self.0 & rhs.0)
    }
}

impl std::fmt::Debug for Control {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_empty() {
            return f.write_str("NONE");
        }
        let names = ["MOVE", "LOOK", "HANDS", "WINDOW"];
        let mut first = true;
        for i in self.bits() {
            if !first {
                f.write_str(" | ")?;
            }
            first = false;
            f.write_str(names[i])?;
        }
        Ok(())
    }
}

/// How urgently a lease wants its controls. A waiter of a higher priority asks the holder to
/// yield at its next safe checkpoint ([`Lease::checkpoint`]); an equal or lower one waits
/// until the holder is done. Only [`Priority::URGENT`] takes the controls by force when the
/// holder ignored the ask for [`crate::Ext::yield_limit`] ticks: a holder that never reaches a
/// safe checkpoint (a swim, a ladder, a bridge) is interrupted by nothing else. Waiters are
/// served by priority, then by arrival.
///
/// ```
/// # #[cfg(feature = "plugins")] {
/// use ghast_ext::Priority;
/// assert!(Priority::URGENT > Priority::HIGH);
/// assert!(Priority::HIGH > Priority::NORMAL);
/// assert_eq!(Priority::default(), Priority::NORMAL);
/// # }
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Priority(u8);

impl Priority {
    /// Background work that gives way to anything.
    pub const LOW: Priority = Priority(0);
    /// The main task's and a plugin's default.
    pub const NORMAL: Priority = Priority(1);
    /// Something that should interrupt normal work at its next safe moment (eating when
    /// hungry); never by force.
    pub const HIGH: Priority = Priority(2);
    /// Something that must interrupt nearly everything (eating at low health, fleeing): a
    /// holder that does not yield within [`crate::Ext::yield_limit`] ticks loses the
    /// controls by force.
    pub const URGENT: Priority = Priority(3);
}

impl Default for Priority {
    fn default() -> Self {
        Priority::NORMAL
    }
}

/// What a [`Lease::checkpoint`] found (the two outcomes are complete: match both).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resume {
    /// The lease kept its controls since the last checkpoint: go on as planned.
    Kept,
    /// The lease lost its controls (it yielded, or they were taken) and has them again: the
    /// world may have changed meanwhile, so plan again from where the bot stands.
    Regained,
}

// ---------------------------------------------------------------------------------------------
// the arbiter (pure)

pub(crate) type LeaseId = u64;
pub(crate) type OwnerId = u32;
/// The main task's owner id.
pub(crate) const MAIN: OwnerId = 0;

/// A lease's state in the arbiter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// Waiting for its controls.
    Waiting,
    /// Holding them.
    Held,
    /// Dropped while holding: still holds them until the release request ran in the tick
    /// (so the holder's own last closures, queued before the drop, still pass).
    Releasing,
}

#[derive(Debug, Clone)]
struct Entry {
    id: LeaseId,
    owner: OwnerId,
    controls: Control,
    priority: Priority,
    state: State,
    /// Taken away since the holder last acknowledged it (a checkpoint).
    lost: bool,
    /// The tick a waiter first asked this holder to yield (it gives its controls away at its
    /// next safe checkpoint).
    asked_since: Option<u64>,
    /// The tick since which an ask that may force stands (an [`Priority::URGENT`] waiter, or
    /// the deadlock rule): the controls are taken [`Arbiter::limit`] ticks later at the latest.
    force_since: Option<u64>,
    /// The highest priority among the waiters that ask this holder because of their priority
    /// (`None`: none does).
    asker: Option<Priority>,
}

impl Entry {
    fn holds(&self) -> bool {
        matches!(self.state, State::Held | State::Releasing)
    }

    fn clear_asks(&mut self) {
        self.asked_since = None;
        self.force_since = None;
        self.asker = None;
    }

    /// Order among waiters: higher priority first, then arrival (ids grow).
    fn key(&self) -> (std::cmp::Reverse<Priority>, LeaseId) {
        (std::cmp::Reverse(self.priority), self.id)
    }
}

/// The order key of an owner's waiting episode (frozen while it waits).
type WaitKey = (std::cmp::Reverse<Priority>, LeaseId);

/// What the last operations changed (drained by the caller).
#[derive(Debug, Default)]
pub(crate) struct Changes {
    /// Leases that got their controls.
    pub(crate) granted: Vec<LeaseId>,
    /// Controls whose keys / buttons must be released (taken away, or moved to another owner).
    pub(crate) reset: Control,
    /// Per control bit: the owner that wrote it last when it moved to another owner (its
    /// fire-and-forget keys come back once the control is free again).
    pub(crate) from: [Option<OwnerId>; 4],
}

/// The arbitration between owners: a plain data structure (no async, no tick context).
#[derive(Debug)]
pub(crate) struct Arbiter {
    entries: Vec<Entry>,
    next_id: LeaseId,
    /// Ticks a holder asked to yield keeps its controls before they are taken by force.
    pub(crate) limit: u64,
    /// The owner that wrote each control last: through a lease (a grant counts as its write),
    /// a fire-and-forget call or a raw closure. A grant to another owner releases the
    /// control's keys first, so the new owner starts with released keys.
    writer: [Option<OwnerId>; 4],
    /// Owners that wait, with the key of their waiting episode.
    episodes: Vec<(OwnerId, WaitKey)>,
    changes: Changes,
    /// Scratch for the waiters' order (kept to avoid allocating).
    order: Vec<usize>,
    /// Scratch for the asks of a settle (kept to avoid allocating).
    asks: Vec<Ask>,
}

/// A waiter's ask to a holder (scratch of [`Arbiter::settle`]).
#[derive(Debug, Clone, Copy)]
struct Ask {
    id: LeaseId,
    /// The ask may force after the limit.
    force: bool,
    /// The waiter's priority when it asks because of it.
    by: Option<Priority>,
}

/// Default for [`Arbiter::limit`].
pub(crate) const DEFAULT_LIMIT: u64 = 40;

impl Arbiter {
    pub(crate) fn new(limit: u64) -> Self {
        Arbiter {
            entries: Vec::new(),
            next_id: 1,
            limit,
            writer: [None; 4],
            episodes: Vec::new(),
            changes: Changes::default(),
            order: Vec::new(),
            asks: Vec::new(),
        }
    }

    /// Forgets every lease (a session ended).
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.episodes.clear();
        self.writer = [None; 4];
        self.changes = Changes::default();
    }

    /// `owner` wrote `controls` (a fire-and-forget call or a raw closure).
    pub(crate) fn note_write(&mut self, owner: OwnerId, controls: Control) {
        for b in controls.bits() {
            self.writer[b] = Some(owner);
        }
    }

    /// The controls `owner` wrote last.
    pub(crate) fn written_by(&self, owner: OwnerId) -> Control {
        Control::ALL
            .bits()
            .filter(|&b| self.writer[b] == Some(owner))
            .fold(Control::NONE, |c, b| c | Control(1 << b))
    }

    /// No lease exists.
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn find(&self, id: LeaseId) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
    }

    /// A lease's state (`None`: it does not exist).
    pub(crate) fn state(&self, id: LeaseId) -> Option<State> {
        self.find(id).map(|i| self.entries[i].state)
    }

    /// Whether the lease holds its controls and its holder knows of every loss: closures
    /// through it may reach the game.
    pub(crate) fn usable(&self, id: LeaseId) -> bool {
        self.find(id)
            .is_some_and(|i| self.entries[i].holds() && !self.entries[i].lost)
    }

    /// The owner holding any of `controls` (`None`: none is held).
    pub(crate) fn holder(&self, controls: Control) -> Option<OwnerId> {
        self.entries
            .iter()
            .find(|e| e.holds() && e.controls.intersects(controls))
            .map(|e| e.owner)
    }

    /// The controls held by owners other than `owner` (the debug builds' raw write warning).
    #[cfg(debug_assertions)]
    pub(crate) fn held_by_others(&self, owner: OwnerId) -> Control {
        let mut c = Control::NONE;
        for e in &self.entries {
            if e.holds() && e.owner != owner {
                c |= e.controls;
            }
        }
        c
    }

    /// Whether `id`'s holder was asked to yield.
    pub(crate) fn asked(&self, id: LeaseId) -> bool {
        self.find(id)
            .is_some_and(|i| self.entries[i].asked_since.is_some())
    }

    /// Takes the changes made since the last call.
    pub(crate) fn take_changes(&mut self) -> Changes {
        std::mem::take(&mut self.changes)
    }

    /// Gives a handled [`Changes`] back (its buffer is reused: no allocation per grant).
    pub(crate) fn recycle(&mut self, mut c: Changes) {
        if self.changes.granted.is_empty() && self.changes.reset.is_empty() {
            c.granted.clear();
            c.reset = Control::NONE;
            c.from = [None; 4];
            self.changes = c;
        }
    }

    /// A new lease of `owner` for `controls`, granted at once when it can be.
    pub(crate) fn request(
        &mut self,
        owner: OwnerId,
        controls: Control,
        priority: Priority,
        now: u64,
    ) -> LeaseId {
        let id = self.next_id;
        self.next_id += 1;
        // nesting: an owner that holds every control asked for already gets the lease at
        // once. It takes nothing from anyone; as a waiter it would start a waiting episode
        // after any other owner's, and the deadlock rule would ask it to yield.
        let own = self
            .entries
            .iter()
            .filter(|e| e.owner == owner && e.holds())
            .fold(Control::NONE, |c, e| c | e.controls);
        self.entries.push(Entry {
            id,
            owner,
            controls,
            priority,
            state: State::Waiting,
            lost: false,
            asked_since: None,
            force_since: None,
            asker: None,
        });
        if !controls.is_empty() && own.contains(controls) {
            let i = self.entries.len() - 1;
            self.grant(i);
        }
        self.settle(now);
        id
    }

    /// Removes a lease (dropped guard or waiter); what it held is free again.
    pub(crate) fn remove(&mut self, id: LeaseId, now: u64) {
        if let Some(i) = self.find(id) {
            self.entries.swap_remove(i);
            self.settle(now);
        }
    }

    /// Marks a held lease as being released (it keeps its controls until [`Arbiter::remove`]).
    pub(crate) fn begin_release(&mut self, id: LeaseId) {
        if let Some(i) = self.find(id)
            && self.entries[i].state == State::Held
        {
            self.entries[i].state = State::Releasing;
            self.entries[i].clear_asks();
        }
    }

    /// Removes every lease of `owner` (a plugin failed); its held controls are reset.
    pub(crate) fn remove_owner(&mut self, owner: OwnerId, now: u64) {
        let mut freed = Control::NONE;
        self.entries.retain(|e| {
            if e.owner == owner {
                if e.holds() {
                    freed |= e.controls;
                }
                false
            } else {
                true
            }
        });
        self.changes.reset |= freed;
        self.settle(now);
    }

    /// The holder of `id` reached a checkpoint: when it was asked to yield and the moment is
    /// `safe`, it gives its controls away (and waits to get them back).
    pub(crate) fn checkpoint(&mut self, id: LeaseId, safe: bool, now: u64) {
        let Some(i) = self.find(id) else { return };
        let e = &self.entries[i];
        if safe && e.state == State::Held && e.asked_since.is_some() {
            let (owner, controls) = (e.owner, e.controls);
            self.take(owner, controls);
            self.settle(now);
        }
    }

    /// The holder of `id` saw that it lost and regained its controls.
    pub(crate) fn acknowledge(&mut self, id: LeaseId) {
        if let Some(i) = self.find(id) {
            self.entries[i].lost = false;
        }
    }

    /// Whether `id`'s holder is asked to yield by a waiter of [`Priority::URGENT`] (because of
    /// its priority).
    pub(crate) fn asked_urgently(&self, id: LeaseId) -> bool {
        self.find(id)
            .is_some_and(|i| self.entries[i].asker == Some(Priority::URGENT))
    }

    /// Start of a tick: holders under an ask that may force for `limit` ticks lose their
    /// controls.
    pub(crate) fn tick(&mut self, now: u64) {
        let mut forced = false;
        loop {
            let late = self.entries.iter().position(|e| {
                e.state == State::Held
                    && e.force_since
                        .is_some_and(|t| now.saturating_sub(t) >= self.limit)
            });
            let Some(i) = late else { break };
            let (owner, controls) = (self.entries[i].owner, self.entries[i].controls);
            log::debug!(
                "lease {} of owner {owner}: {controls:?} taken by force",
                self.entries[i].id
            );
            self.take(owner, controls);
            forced = true;
        }
        if forced {
            self.settle(now);
        }
    }

    /// Whether [`Arbiter::tick`] has anything to do (an ask that may force stands), or a
    /// holder is asked by an urgent waiter (the executor's open-window lease looks at that).
    pub(crate) fn has_asks(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.force_since.is_some() || e.asker == Some(Priority::URGENT))
    }

    /// Every held lease of `owner` that shares a control with `controls` loses its controls
    /// (and waits to get them back, in its old place).
    fn take(&mut self, owner: OwnerId, controls: Control) {
        let mut taken = Control::NONE;
        let mut first: Option<WaitKey> = None;
        for e in &mut self.entries {
            if e.owner == owner && e.state == State::Held && e.controls.intersects(controls) {
                e.state = State::Waiting;
                e.lost = true;
                e.clear_asks();
                taken |= e.controls;
                let k = e.key();
                if first.is_none_or(|f| k < f) {
                    first = Some(k);
                }
            }
        }
        // what the owner still holds through other leases stays pressed
        let still = self
            .entries
            .iter()
            .filter(|e| e.owner == owner && e.holds())
            .fold(Control::NONE, |c, e| c | e.controls);
        self.changes.reset |= taken.without(still);
        if let Some(k) = first
            && !self.episodes.iter().any(|(o, _)| *o == owner)
        {
            self.episodes.push((owner, k));
        }
    }

    /// The key of `owner`'s waiting episode (it must wait).
    fn episode(&self, owner: OwnerId) -> Option<WaitKey> {
        self.episodes
            .iter()
            .find(|(o, _)| *o == owner)
            .map(|(_, k)| *k)
    }

    /// Grants what can be granted, takes from waiting owners what an earlier waiting owner
    /// needs, and asks holders of a lower priority to yield.
    fn settle(&mut self, now: u64) {
        // waiting episodes: an owner that starts waiting gets the key of its first waiter in
        // order, kept until it waits no more
        for i in 0..self.entries.len() {
            let e = &self.entries[i];
            if e.state != State::Waiting || self.episode(e.owner).is_some() {
                continue;
            }
            let owner = e.owner;
            let k = self
                .entries
                .iter()
                .filter(|x| x.owner == owner && x.state == State::Waiting)
                .map(Entry::key)
                .min();
            if let Some(k) = k {
                self.episodes.push((owner, k));
            }
        }
        // one pass over the waiters in order: grant, or ask the holders in the way (nothing is
        // taken here: a holder gives its controls away at its own safe checkpoint, or by
        // force in `tick` once an ask that may force is `limit` ticks old)
        let entries = &self.entries;
        let episodes = &self.episodes;
        let ep = |o: OwnerId| episodes.iter().find(|(x, _)| *x == o).map(|(_, k)| *k);
        self.order.clear();
        self.order.extend(
            entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.state == State::Waiting)
                .map(|(i, _)| i),
        );
        self.order
            .sort_by_key(|&i| (ep(entries[i].owner), entries[i].key()));
        let mut asks = std::mem::take(&mut self.asks);
        asks.clear();
        let mut reserved: [Option<OwnerId>; 4] = [None; 4];
        for k in 0..self.order.len() {
            let wi = self.order[k];
            let (owner, controls, priority) = {
                let w = &self.entries[wi];
                (w.owner, w.controls, w.priority)
            };
            if controls
                .bits()
                .any(|b| reserved[b].is_some_and(|o| o != owner))
            {
                for b in controls.bits() {
                    reserved[b].get_or_insert(owner);
                }
                continue;
            }
            let mine = self.episode(owner);
            let mut conflict = false;
            for h in &self.entries {
                if h.owner == owner || !h.holds() || !h.controls.intersects(controls) {
                    continue;
                }
                conflict = true;
                if h.state != State::Held {
                    // released already: free once its request ran
                    continue;
                }
                let by_priority = h.priority < priority;
                // deadlock rule: a holder that waits itself, and started waiting after this
                // waiter's owner, is asked whatever the priorities (and forced after the limit)
                let waits = self
                    .entries
                    .iter()
                    .any(|e| e.owner == h.owner && e.state == State::Waiting);
                let deadlock =
                    waits && matches!((mine, self.episode(h.owner)), (Some(a), Some(b)) if a < b);
                if by_priority || deadlock {
                    asks.push(Ask {
                        id: h.id,
                        force: deadlock || priority == Priority::URGENT,
                        by: by_priority.then_some(priority),
                    });
                }
            }
            if !conflict {
                self.grant(wi);
                continue;
            }
            for b in controls.bits() {
                reserved[b].get_or_insert(owner);
            }
        }
        for e in &mut self.entries {
            let mut asked = false;
            let mut force = false;
            let mut by: Option<Priority> = None;
            if e.state == State::Held {
                for a in asks.iter().filter(|a| a.id == e.id) {
                    asked = true;
                    force |= a.force;
                    by = by.max(a.by);
                }
            }
            if asked {
                e.asked_since.get_or_insert(now);
                if force {
                    e.force_since.get_or_insert(now);
                } else {
                    e.force_since = None;
                }
                e.asker = by;
            } else {
                e.clear_asks();
            }
        }
        self.asks = asks;
        let entries = &self.entries;
        self.episodes.retain(|(o, _)| {
            entries
                .iter()
                .any(|e| e.owner == *o && e.state == State::Waiting)
        });
    }

    fn grant(&mut self, i: usize) {
        let e = &mut self.entries[i];
        e.state = State::Held;
        e.clear_asks();
        let (owner, controls, id) = (e.owner, e.controls, e.id);
        for b in controls.bits() {
            if let Some(o) = self.writer[b]
                && o != owner
            {
                self.changes.reset |= Control(1 << b);
                self.changes.from[b].get_or_insert(o);
            }
            self.writer[b] = Some(owner);
        }
        self.changes.granted.push(id);
    }

    /// Checks the invariants (tests).
    #[cfg(test)]
    fn check_invariants(&self) {
        // one owner per control
        for b in 0..4 {
            let c = Control(1 << b);
            let owners: Vec<OwnerId> = self
                .entries
                .iter()
                .filter(|e| e.holds() && e.controls.intersects(c))
                .map(|e| e.owner)
                .collect();
            assert!(
                owners.windows(2).all(|w| w[0] == w[1]),
                "{c:?} held by {owners:?}: {:#?}",
                self.entries
            );
        }
        // a waiter whose controls are all free, with no earlier waiter of another owner on
        // them, would have been granted (no lost wake-up)
        let free_waiter = self.entries.iter().find(|w| {
            w.state == State::Waiting
                && self.holder_other(w).is_none()
                && !self.entries.iter().any(|v| {
                    v.state == State::Waiting
                        && v.owner != w.owner
                        && v.controls.intersects(w.controls)
                        && (self.episode(v.owner), v.key()) < (self.episode(w.owner), w.key())
                })
        });
        assert!(
            free_waiter.is_none(),
            "{free_waiter:?} could run: {:#?}",
            self.entries
        );
    }

    #[cfg(test)]
    fn holder_other(&self, w: &Entry) -> Option<OwnerId> {
        self.entries
            .iter()
            .find(|h| h.owner != w.owner && h.holds() && h.controls.intersects(w.controls))
            .map(|h| h.owner)
    }
}

// ---------------------------------------------------------------------------------------------
// keys released on a hand-over

/// Releases the keys / buttons of `controls` (a hand-over: the old holder's keys must not
/// drive the new holder's player).
pub(crate) fn reset_keys(ctx: &mut TickContext<'_>, s: &mut Shared, controls: Control) {
    if controls.intersects(Control::MOVE) {
        ctx.set_controls(Controls::NONE);
    }
    if controls.intersects(Control::HANDS) {
        ctx.set_buttons(Buttons::default());
        s.clear_right();
    }
}

/// Queues the release of `controls`' keys as a request (in front of whatever the new holder
/// queues after it was woken).
pub(crate) fn queue_reset(s: &mut Shared, weak: Weak<Mutex<Shared>>, controls: Control) {
    if controls.intersects(Control::MOVE | Control::HANDS) {
        s.requests.push_back(Box::new(move |ctx| {
            if let Some(sh) = weak.upgrade() {
                let mut s = lock(&sh);
                reset_keys(ctx, &mut s, controls);
            }
        }));
    }
}

// ---------------------------------------------------------------------------------------------
// remembered fire-and-forget controls

/// What a fire-and-forget call sets: the latest value per owner and key counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keys {
    /// The movement keys ([`Bot::set_controls`]).
    Controls(Controls),
    /// The right button down or up ([`Bot::activate_item`] / [`Bot::deactivate_item`]).
    Right(bool),
    /// The held slot ([`Bot::select_slot`]).
    Slot(u8),
}

impl Keys {
    /// The control the keys belong to.
    pub(crate) fn control(self) -> Control {
        match self {
            Keys::Controls(_) => Control::MOVE,
            Keys::Right(_) | Keys::Slot(_) => Control::HANDS,
        }
    }

    /// Whether `other` sets the same key (its value replaces this one).
    fn same_key(self, other: Keys) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    /// Writes the keys.
    fn apply(self, ctx: &mut TickContext<'_>, s: &mut Shared) {
        match self {
            Keys::Controls(c) => ctx.set_controls(c),
            Keys::Right(down) => s.set_right(ctx, down),
            Keys::Slot(k) => ctx.select_slot(k),
        }
    }
}

/// A fire-and-forget value of an owner: remembered while another owner holds its control
/// (applied once the control is free again), or standing (the owner's latest value, given
/// back after another owner held the control).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deferred {
    pub(crate) owner: OwnerId,
    pub(crate) keys: Keys,
}

/// Puts `d` into `list`, replacing the owner's value of the same key.
fn remember(list: &mut Vec<Deferred>, d: Deferred) {
    list.retain(|x| !(x.owner == d.owner && x.keys.same_key(d.keys)));
    list.push(d);
}

impl Shared {
    /// Applies `owner`'s fire-and-forget `keys` now (the control is not held by another
    /// owner): it is the control's last writer, and with plugins the value stands (it comes
    /// back after another owner held the control) unless the owner holds the control through
    /// a lease now: a value written inside one's own lease belongs to that lease (like a
    /// raw closure's) and never comes back.
    pub(crate) fn apply_keys(&mut self, ctx: &mut TickContext<'_>, owner: OwnerId, keys: Keys) {
        keys.apply(ctx, self);
        if self.multi() {
            self.arb.note_write(owner, keys.control());
            if self.arb.holder(keys.control()) == Some(owner) {
                self.standing
                    .retain(|d| !(d.owner == owner && d.keys.same_key(keys)));
            } else {
                remember(&mut self.standing, Deferred { owner, keys });
            }
        }
    }

    /// A raw closure (or a lease's) of `owner` changed `controls`: it is their last writer,
    /// and the owner's standing fire-and-forget values of them are superseded.
    pub(crate) fn wrote(&mut self, owner: OwnerId, controls: Control) {
        self.arb.note_write(owner, controls);
        self.standing
            .retain(|d| !(d.owner == owner && controls.contains(d.keys.control())));
    }

    /// Controls moved from their last writer to another owner (`from` per control bit): the
    /// old writer's standing fire-and-forget values are remembered, to come back once the
    /// control is free again (unless the owner takes it or sets another value meanwhile).
    pub(crate) fn hand_over(&mut self, from: &[Option<OwnerId>; 4]) {
        for (b, o) in from.iter().enumerate() {
            let Some(o) = *o else { continue };
            let c = Control(1 << b);
            let mut i = 0;
            while i < self.standing.len() {
                let d = self.standing[i];
                if d.owner == o && d.keys.control() == c {
                    self.standing.swap_remove(i);
                    remember(&mut self.deferred, d);
                } else {
                    i += 1;
                }
            }
        }
    }

    /// Forgets the fire-and-forget values of `owner` (a plugin failed).
    pub(crate) fn forget_keys(&mut self, owner: OwnerId) {
        self.standing.retain(|d| d.owner != owner);
        self.deferred.retain(|d| d.owner != owner);
    }
}

impl Bot {
    /// A fire-and-forget call (set_controls, activate_item, select_slot): applied in the tick
    /// like [`Bot::act`] when no other owner holds its control then; while one does, the
    /// value is remembered (the latest per key wins) and applied once the control is free
    /// again, or dropped when this owner takes the control itself.
    pub(crate) fn act_or_defer(&self, keys: Keys) {
        let owner = self.owner;
        let mut s = self.lock();
        if s.closed.is_some() {
            return;
        }
        if !s.multi() {
            // one owner: nobody else holds a control, nothing to remember
            match keys {
                Keys::Controls(c) => s.requests.push_back(Box::new(move |ctx| {
                    ctx.set_controls(c);
                })),
                Keys::Slot(k) => s
                    .requests
                    .push_back(Box::new(move |ctx| ctx.select_slot(k))),
                // the right button's queue lives in the shared state
                Keys::Right(_) => {
                    let weak = s.me.clone();
                    s.requests.push_back(Box::new(move |ctx| {
                        if let Some(sh) = weak.upgrade() {
                            keys.apply(ctx, &mut lock(&sh));
                        }
                    }));
                }
            }
            return;
        }
        let weak = s.me.clone();
        s.requests.push_back(Box::new(move |ctx| {
            let Some(sh) = weak.upgrade() else { return };
            let mut s = lock(&sh);
            if s.arb.holder(keys.control()).is_some_and(|o| o != owner) {
                remember(&mut s.deferred, Deferred { owner, keys });
                return;
            }
            s.apply_keys(ctx, owner, keys);
        }));
    }

    /// A fire-and-forget action on the hands (a swing, a click): done in the tick like
    /// [`Bot::act`], or dropped when another owner holds `controls` then (a click is no
    /// state to give back later).
    pub(crate) fn act_unless_held<F>(&self, controls: Control, f: F)
    where
        F: FnOnce(&mut TickContext<'_>) + Send + 'static,
    {
        let owner = self.owner;
        {
            let mut s = self.lock();
            if s.closed.is_some() {
                return;
            }
            if !s.multi() {
                // one owner: nobody else holds a control
                let watch = self.raw_watch(&s);
                s.requests.push_back(Box::new(move |ctx| watch.run(ctx, f)));
                return;
            }
        }
        let shared = Arc::downgrade(&self.shared);
        self.act(move |ctx| {
            let held = shared
                .upgrade()
                .is_some_and(|sh| lock(&sh).arb.holder(controls).is_some_and(|o| o != owner));
            if held {
                log::debug!("owner {owner}: {controls:?} held by another owner, action dropped");
            } else {
                f(ctx);
            }
        });
    }

    /// A lease on `controls` for this handle's owner, at its priority (see
    /// [`Bot::acquire`]); always compiled (the helpers use it).
    pub(crate) fn lease(&self, controls: Control) -> Acquire {
        let session = self.lock().session;
        Acquire {
            bot: self.clone(),
            controls,
            session,
            id: None,
            mark: None,
            done: false,
        }
    }

    /// Takes `controls` for this handle's owner (the main task or a plugin) at the handle's
    /// priority ([`Bot::with_priority`]): resolves at once when no other owner holds or waits
    /// for them (always, without plugins), otherwise once the holders are done or yielded.
    /// Re-acquiring controls the owner holds already nests.
    ///
    /// Fails with [`Error::Disconnected`] when the session ends, and with [`Error::Died`] /
    /// [`Error::Teleported`] when the player dies or is teleported while it waits. Dropping
    /// the future gives up the place in the queue; dropping the [`Lease`] releases it.
    ///
    /// ```no_run
    /// use ghast_ext::{Control, Resume};
    /// # #[cfg(feature = "plugins")]
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let lease = bot.acquire(Control::MOVE | Control::LOOK).await?;
    /// loop {
    ///     if lease.checkpoint(true).await? == Resume::Regained {
    ///         // someone else drove meanwhile: plan again
    ///     }
    ///     let done = lease
    ///         .with(|ctx| {
    ///             ctx.set_aim(90.0, 0.0);
    ///             ctx.pose().pos.x < -20.0
    ///         })
    ///         .await;
    ///     match done {
    ///         Ok(true) => break,
    ///         Ok(false) | Err(ghast_ext::Error::ControlLost) => bot.next_tick().await,
    ///         Err(e) => return Err(e),
    ///     }
    /// }
    /// # Ok(()) }
    /// ```
    #[cfg(feature = "plugins")]
    pub fn acquire(&self, controls: Control) -> Acquire {
        self.lease(controls)
    }

    /// The same handle with another lease priority (the handle's owner stays): leases taken
    /// through it, also by the helpers, use `priority`. Default: the plugin's
    /// [`crate::Plugin::priority`], [`Priority::NORMAL`] for the main task.
    ///
    /// ```no_run
    /// use ghast_ext::{Control, Priority};
    /// # #[cfg(feature = "plugins")]
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let urgent = bot.with_priority(Priority::URGENT);
    /// let lease = urgent.acquire(Control::ALL).await?;
    /// # Ok(()) }
    /// ```
    #[cfg(feature = "plugins")]
    #[must_use]
    pub fn with_priority(&self, priority: Priority) -> Bot {
        let mut b = self.clone();
        b.priority = priority;
        b
    }

    /// The handle's lease priority ([`Bot::with_priority`]).
    #[cfg(feature = "plugins")]
    #[must_use]
    pub fn priority(&self) -> Priority {
        self.priority
    }
}

// ---------------------------------------------------------------------------------------------
// futures and the guard

/// The future of [`Bot::acquire`].
#[must_use = "futures do nothing unless awaited"]
pub struct Acquire {
    bot: Bot,
    controls: Control,
    session: u64,
    id: Option<LeaseId>,
    mark: Option<Mark>,
    done: bool,
}

impl std::fmt::Debug for Acquire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Acquire")
            .field("controls", &self.controls)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Future for Acquire {
    type Output = Result<Lease, Error>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        if this.done {
            return Poll::Ready(Err(Error::Cancelled));
        }
        let mut s = this.bot.lock();
        if s.closed.is_some() || s.session != this.session {
            this.id = None;
            this.done = true;
            return Poll::Ready(Err(Error::Disconnected));
        }
        if !s.multi() {
            // one owner (no plugin installed, fixed for the run): nothing to arbitrate, the
            // lease is granted at once and never lost; it costs no arbiter entry
            this.done = true;
            return Poll::Ready(Ok(Lease {
                bot: this.bot.clone(),
                id: 0,
                session: this.session,
                controls: this.controls,
                multi: false,
            }));
        }
        let id = match this.id {
            Some(id) => id,
            None => {
                let now = s.tick;
                let id = s
                    .arb
                    .request(this.bot.owner, this.controls, this.bot.priority, now);
                this.id = Some(id);
                s.arb_changed();
                id
            }
        };
        match s.arb.state(id) {
            Some(State::Held | State::Releasing) => {
                s.arb.acknowledge(id);
                s.forget_wakers(id);
                this.done = true;
                Poll::Ready(Ok(Lease {
                    bot: this.bot.clone(),
                    id,
                    session: this.session,
                    controls: this.controls,
                    multi: true,
                }))
            }
            Some(State::Waiting) => {
                let mark = *this.mark.get_or_insert_with(|| s.mark());
                if let Err(e) = s.check(mark) {
                    let now = s.tick;
                    s.arb.remove(id, now);
                    s.forget_wakers(id);
                    s.arb_changed();
                    this.id = None;
                    this.done = true;
                    return Poll::Ready(Err(e));
                }
                s.set_waker(id, cx.waker());
                Poll::Pending
            }
            None => {
                this.id = None;
                this.done = true;
                Poll::Ready(Err(Error::Cancelled))
            }
        }
    }
}

impl Drop for Acquire {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let Some(id) = self.id else { return };
        let mut s = self.bot.lock();
        if s.closed.is_some() || s.session != self.session {
            return;
        }
        let now = s.tick;
        s.arb.remove(id, now);
        s.forget_wakers(id);
        s.arb_changed();
    }
}

/// Controls held by one owner ([`Bot::acquire`]). Dropping it releases them (after the
/// closures it queued before, so a helper's "release the keys" on drop still runs).
///
/// While a lease is held, [`Lease::with`] / [`Lease::act`] reach the game; once another owner
/// took the controls (it asked and the holder yielded at a safe checkpoint, or an
/// [`Priority::URGENT`] owner or the deadlock rule asked and the holder ignored it for
/// [`crate::Ext::yield_limit`] ticks), they are refused with [`Error::ControlLost`] until the
/// holder calls [`Lease::checkpoint`], which waits to get the controls back and says
/// [`Resume::Regained`]. A lease that holds controls and waits for more (another
/// [`Bot::acquire`] by the same owner) should pass a safe checkpoint first when it can: an
/// owner that waits already then gets the controls there, not by force after the limit.
///
/// Dropping a lease leaves the keys, the buttons and the held slot as they are: release
/// what you pressed (and select the slot you changed back) through the lease before you
/// drop it, also on your error paths, or the next owner's player keeps walking or using.
/// Only a hand-over to another owner releases the keys and buttons by itself. The helpers
/// do this for their own keys. Once the controls are free, fire-and-forget values another
/// owner set without a lease while this one held them ([`Bot::set_controls`],
/// [`Bot::select_slot`], ...) are applied; values the holder set itself inside its lease,
/// also through fire-and-forget calls, are never given back later. A lease that holds
/// [`Control::WINDOW`] after another owner had it empties the cursor ([`Bot::stow_cursor`])
/// before it closes a window.
///
/// ```no_run
/// # #[cfg(feature = "plugins")]
/// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
/// use ghast_client::Controls;
/// let lease = bot.acquire(ghast_ext::Control::MOVE).await?;
/// let jump = Controls { jump: true, ..Controls::NONE };
/// lease.with(move |ctx| ctx.set_controls(jump)).await?;
/// bot.wait_ticks(10).await;
/// lease.with(|ctx| ctx.set_controls(Controls::NONE)).await?; // let go first
/// drop(lease);
/// # Ok(()) }
/// ```
#[must_use = "dropping a Lease releases its controls at once"]
pub struct Lease {
    bot: Bot,
    id: LeaseId,
    session: u64,
    controls: Control,
    /// Plugins are installed: the lease is in the arbiter (without plugins it is granted at
    /// once, never lost, and its closures run without a check).
    multi: bool,
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lease")
            .field("controls", &self.controls)
            .field("held", &self.is_held())
            .finish_non_exhaustive()
    }
}

impl Lease {
    /// The controls this lease is for.
    ///
    /// ```no_run
    /// # #[cfg(feature = "plugins")]
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let lease = bot.acquire(ghast_ext::Control::LOOK).await?;
    /// assert_eq!(lease.controls(), ghast_ext::Control::LOOK);
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub fn controls(&self) -> Control {
        self.controls
    }

    /// Whether the lease holds its controls now and its holder knows of every loss (a
    /// [`Lease::with`] made now would pass).
    ///
    /// ```no_run
    /// # #[cfg(feature = "plugins")]
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let lease = bot.acquire(ghast_ext::Control::LOOK).await?;
    /// assert!(lease.is_held());
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub fn is_held(&self) -> bool {
        let s = self.bot.lock();
        s.closed.is_none() && s.session == self.session && (!self.multi || s.arb.usable(self.id))
    }

    /// Whether an owner with a higher priority waits for these controls (the next
    /// [`Lease::checkpoint`]`(true)` yields).
    ///
    /// ```no_run
    /// # #[cfg(feature = "plugins")]
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let lease = bot.acquire(ghast_ext::Control::HANDS).await?;
    /// if lease.asked_to_yield() { /* finish the current step quickly */ }
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub fn asked_to_yield(&self) -> bool {
        if !self.multi {
            return false;
        }
        let s = self.bot.lock();
        s.session == self.session && s.arb.asked(self.id)
    }

    /// A point in the holder's work. When another owner asked for the controls and `safe` is
    /// true (nothing half-done: no dig in progress, standing still, no click in flight), the
    /// lease gives them away here and waits to get them back. Resolves at once with
    /// [`Resume::Kept`] when nothing happened, or with [`Resume::Regained`] once the lease
    /// holds its controls again after a loss (also a forced one): plan again then.
    ///
    /// Fails with [`Error::Disconnected`] when the session ends and with [`Error::Died`] /
    /// [`Error::Teleported`] when the player dies or is teleported while it waits.
    ///
    /// Several tasks may wait at checkpoints of one lease (it is shared with an `Arc`): all
    /// of them resume once the controls are back, and the first to look says
    /// [`Resume::Regained`] (the loss is acknowledged once). A safe checkpoint speaks for the
    /// whole owner: when it yields, every lease of the owner that shares a control with this
    /// one loses its controls too, also another task's in the middle of its work.
    ///
    /// ```no_run
    /// # #[cfg(feature = "plugins")]
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// use ghast_ext::{Control, Resume};
    ///
    /// let lease = bot.acquire(Control::MOVE).await?;
    /// for _ in 0..100 {
    ///     if lease.checkpoint(bot.pose().on_ground).await? == Resume::Regained {
    ///         // replan
    ///     }
    ///     bot.next_tick().await;
    /// }
    /// # Ok(()) }
    /// ```
    pub fn checkpoint(&self, safe: bool) -> Checkpoint {
        Checkpoint {
            bot: self.bot.clone(),
            id: self.id,
            session: self.session,
            safe,
            multi: self.multi,
            polled: false,
            mark: None,
        }
    }

    /// Runs `f` with the tick's context like [`Bot::with`], only while the lease holds its
    /// controls: fails with [`Error::ControlLost`] (and `f` does not run) when another owner
    /// took them before `f`'s turn came (call [`Lease::checkpoint`] then).
    ///
    /// ```no_run
    /// # #[cfg(feature = "plugins")]
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let lease = bot.acquire(ghast_ext::Control::LOOK).await?;
    /// lease.with(|ctx| ctx.set_aim(0.0, 45.0)).await?;
    /// # Ok(()) }
    /// ```
    pub fn with<R, F>(&self, f: F) -> impl Future<Output = Result<R, Error>> + Send + 'static
    where
        R: Send + 'static,
        F: FnOnce(&mut TickContext<'_>) -> R + Send + 'static,
    {
        let (id, session) = (self.id, self.session);
        let w = if self.multi {
            let shared = Arc::downgrade(&self.bot.shared);
            self.bot.with_in(None, move |ctx| {
                if !usable(&shared, id, session) {
                    return None;
                }
                Some(f(ctx))
            })
        } else {
            // one owner: never lost, nothing to check in the tick
            self.bot.with_in(Some(session), move |ctx| Some(f(ctx)))
        };
        async move { w.await?.ok_or(Error::ControlLost) }
    }

    /// Queues `f` like [`Bot::act`], run only while the lease holds its controls (a lost
    /// lease drops it): for a guard's "release the keys" on drop.
    ///
    /// ```no_run
    /// # #[cfg(feature = "plugins")]
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let lease = bot.acquire(ghast_ext::Control::MOVE).await?;
    /// lease.act(|ctx| ctx.set_controls(ghast_client::Controls::NONE));
    /// # Ok(()) }
    /// ```
    pub fn act<F>(&self, f: F)
    where
        F: FnOnce(&mut TickContext<'_>) + Send + 'static,
    {
        let (id, session) = (self.id, self.session);
        if self.multi {
            let shared = Arc::downgrade(&self.bot.shared);
            self.bot.act_in(None, move |ctx| {
                if usable(&shared, id, session) {
                    f(ctx);
                }
            });
        } else {
            self.bot.act_in(Some(session), f);
        }
    }
}

impl Lease {
    /// The owner of the lease.
    pub(crate) fn owner(&self) -> OwnerId {
        self.bot.owner
    }

    /// The lease's id in the arbiter.
    pub(crate) fn id(&self) -> LeaseId {
        self.id
    }

    /// Runs `f` with the tick's context like [`Bot::with`] in any case, telling it whether
    /// the lease may reach the game now (`false`: write nothing). For state moved into the
    /// closure that must come back even when the controls were taken.
    pub(crate) fn with_usable<R, F>(&self, f: F) -> crate::With<R>
    where
        R: Send + 'static,
        F: FnOnce(&mut TickContext<'_>, bool) -> R + Send + 'static,
    {
        let (id, session) = (self.id, self.session);
        if self.multi {
            let shared = Arc::downgrade(&self.bot.shared);
            self.bot.with_in(None, move |ctx| {
                let u = usable(&shared, id, session);
                f(ctx, u)
            })
        } else {
            self.bot.with_in(Some(session), move |ctx| f(ctx, true))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// the helpers' hold on their controls

/// A helper's lease on the controls it uses, with its safe moments.
///
/// A helper writes through [`Hold::with`] / [`Hold::act`] and passes [`Hold::point`] once per
/// tick. Another owner that asked for the controls gets them at a point that is safe (and
/// outside a [`Hold::quiet`] section); a refused closure or a point that gave the controls
/// away fails with [`Error::ControlLost`], and the helper's entry starts over after
/// [`Hold::regain`]. Without plugins every step resolves at once and adds nothing.
pub(crate) struct Hold {
    lease: Lease,
    /// Open [`Hold::quiet`] sections.
    quiet: std::sync::atomic::AtomicU32,
}

impl std::fmt::Debug for Hold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hold").field("lease", &self.lease).finish()
    }
}

impl Bot {
    /// A hold on `controls` for this handle's owner (waits while another owner has them).
    pub(crate) async fn hold(&self, controls: Control) -> Result<Hold, Error> {
        Ok(Hold {
            lease: self.lease(controls).await?,
            quiet: std::sync::atomic::AtomicU32::new(0),
        })
    }
}

impl Hold {
    /// [`Lease::with`].
    pub(crate) fn with<R, F>(&self, f: F) -> impl Future<Output = Result<R, Error>> + Send + 'static
    where
        R: Send + 'static,
        F: FnOnce(&mut TickContext<'_>) -> R + Send + 'static,
    {
        self.lease.with(f)
    }

    /// [`Lease::act`].
    pub(crate) fn act<F>(&self, f: F)
    where
        F: FnOnce(&mut TickContext<'_>) + Send + 'static,
    {
        self.lease.act(f);
    }

    /// [`Lease::with_usable`].
    pub(crate) fn with_usable<R, F>(&self, f: F) -> crate::With<R>
    where
        R: Send + 'static,
        F: FnOnce(&mut TickContext<'_>, bool) -> R + Send + 'static,
    {
        self.lease.with_usable(f)
    }

    /// Whether another owner asked for the controls (the walks ask before each tick).
    #[cfg(feature = "pathfinder")]
    pub(crate) fn asked(&self) -> bool {
        self.lease.asked_to_yield()
    }

    /// The controls held.
    pub(crate) fn controls(&self) -> Control {
        self.lease.controls
    }

    /// [`Error::ControlLost`] when the hold lost its controls since its last point (after a
    /// [`Hold::act`] whose effect the helper relies on: a lost hold dropped it).
    pub(crate) fn still_held(&self) -> Result<(), Error> {
        // one owner: never lost
        if !self.lease.multi || self.lease.is_held() {
            Ok(())
        } else {
            Err(Error::ControlLost)
        }
    }

    /// A tick boundary of the helper: when another owner asked for the controls and the
    /// moment is `safe` (and no quiet section is open, and no container this owner opened
    /// is open while the hold has WINDOW), they are given away here, and once they are back
    /// this fails with [`Error::ControlLost`] (the helper starts over).
    pub(crate) async fn point(&self, safe: bool) -> Result<(), Error> {
        if !self.lease.multi {
            // one owner: nobody asks, nothing to give away
            return Ok(());
        }
        let mut safe = safe && self.quiet.load(std::sync::atomic::Ordering::Relaxed) == 0;
        if safe && self.lease.controls.intersects(Control::WINDOW) {
            // an open container keeps WINDOW until it is closed
            let s = self.lease.bot.lock();
            if s.window_lease
                .as_ref()
                .is_some_and(|(_, l)| l.bot.owner == self.lease.bot.owner)
            {
                safe = false;
            }
        }
        match self.lease.checkpoint(safe).await? {
            Resume::Kept => Ok(()),
            Resume::Regained => Err(Error::ControlLost),
        }
    }

    /// A hold on `more` on top of this one (the helper found it needs more controls). While
    /// it waits for them, what this owner holds may be in the way of an owner that waits
    /// already; the deadlock rule then asks this owner to yield, but the helper waits here
    /// and passes no point, so the controls would only go by force after the limit. With
    /// `safe` (nothing half done) the helper passes a safe point first: an owner that asked
    /// already gets the controls here, and the helper starts over afterwards
    /// ([`Error::ControlLost`]).
    pub(crate) async fn widen(&self, more: Control, safe: bool) -> Result<Hold, Error> {
        if safe {
            self.point(true).await?;
        }
        self.lease.bot.hold(more).await
    }

    /// After [`Error::ControlLost`]: waits until the controls are back (gives them away here
    /// first when asked: the helper is at its start again).
    pub(crate) async fn regain(&self) -> Result<(), Error> {
        if !self.lease.multi {
            // never lost (only a closure of its own can fail with ControlLost then)
            return Ok(());
        }
        self.lease.checkpoint(true).await.map(|_| ())
    }

    /// A section in which no point is safe (a stack on the cursor, a click sequence, eating);
    /// ends when the guard is dropped.
    pub(crate) fn quiet(&self) -> Quiet<'_> {
        self.quiet
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Quiet(&self.quiet)
    }
}

/// An open [`Hold::quiet`] section.
pub(crate) struct Quiet<'a>(&'a std::sync::atomic::AtomicU32);

impl Drop for Quiet<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Runs a helper's entry, starting it over after a loss of its controls (the error never
/// reaches the caller): `retry!(hold, expr)` with `expr` an `async` expression evaluated
/// anew for each attempt.
macro_rules! retry {
    ($h:expr, $e:expr) => {
        loop {
            match $e {
                Err($crate::Error::ControlLost) => $h.regain().await?,
                r => break r,
            }
        }
    };
}
pub(crate) use retry;

/// Releases keys of a helper's hold when the helper ends early (dropped, failed, cancelled),
/// through the lease: a hold that lost its controls releases nothing (the hand-over did, and
/// the keys may be the next owner's now).
pub(crate) struct Release<'a> {
    hold: Option<&'a Hold>,
    release: fn(&mut TickContext<'_>),
}

impl<'a> Release<'a> {
    /// Runs `release` through `hold`'s lease when dropped armed.
    pub(crate) fn new(hold: &'a Hold, release: fn(&mut TickContext<'_>)) -> Self {
        Release {
            hold: Some(hold),
            release,
        }
    }

    /// Releases the mouse buttons.
    pub(crate) fn buttons(hold: &'a Hold) -> Self {
        Release::new(hold, |ctx| ctx.set_buttons(Buttons::default()))
    }

    /// Releases the movement keys.
    pub(crate) fn keys(hold: &'a Hold) -> Self {
        Release::new(hold, |ctx| ctx.set_controls(Controls::NONE))
    }

    /// The helper ended normally: nothing to release.
    pub(crate) fn disarm(&mut self) {
        self.hold = None;
    }
}

impl Drop for Release<'_> {
    fn drop(&mut self) {
        if let Some(h) = self.hold.take() {
            h.act(self.release);
        }
    }
}

/// Whether lease `id` of `session` may reach the game now.
fn usable(shared: &Weak<Mutex<Shared>>, id: LeaseId, session: u64) -> bool {
    shared.upgrade().is_some_and(|sh| {
        let s = lock(&sh);
        s.session == session && s.arb.usable(id)
    })
}

impl Drop for Lease {
    fn drop(&mut self) {
        if !self.multi {
            // never in the arbiter
            return;
        }
        let mut s = self.bot.lock();
        if s.closed.is_some() || s.session != self.session {
            return;
        }
        match s.arb.state(self.id) {
            Some(State::Held) => {
                // released in the tick, after the closures queued before the drop
                s.arb.begin_release(self.id);
                let weak = Arc::downgrade(&self.bot.shared);
                let (id, session) = (self.id, self.session);
                s.requests.push_back(Box::new(move |_ctx| {
                    if let Some(sh) = weak.upgrade() {
                        let mut s = lock(&sh);
                        if s.session == session {
                            let now = s.tick;
                            s.arb.remove(id, now);
                            s.arb_changed();
                        }
                    }
                }));
            }
            Some(_) => {
                let now = s.tick;
                s.arb.remove(self.id, now);
                s.forget_wakers(self.id);
                s.arb_changed();
            }
            None => {}
        }
    }
}

/// The future of [`Lease::checkpoint`].
#[must_use = "futures do nothing unless awaited"]
pub struct Checkpoint {
    bot: Bot,
    id: LeaseId,
    session: u64,
    safe: bool,
    /// [`Lease`]'s: without plugins nothing can be lost.
    multi: bool,
    polled: bool,
    mark: Option<Mark>,
}

impl std::fmt::Debug for Checkpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Checkpoint")
            .field("safe", &self.safe)
            .finish_non_exhaustive()
    }
}

impl Future for Checkpoint {
    type Output = Result<Resume, Error>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        let mut s = this.bot.lock();
        if s.closed.is_some() || s.session != this.session {
            return Poll::Ready(Err(Error::Disconnected));
        }
        if !this.multi {
            return Poll::Ready(Ok(Resume::Kept));
        }
        if !this.polled {
            this.polled = true;
            let now = s.tick;
            s.arb.checkpoint(this.id, this.safe, now);
            s.arb_changed();
        }
        match s.arb.state(this.id) {
            Some(State::Held | State::Releasing) => {
                s.forget_waker(this.id, cx.waker());
                if s.arb.usable(this.id) {
                    Poll::Ready(Ok(Resume::Kept))
                } else {
                    s.arb.acknowledge(this.id);
                    Poll::Ready(Ok(Resume::Regained))
                }
            }
            Some(State::Waiting) => {
                let mark = *this.mark.get_or_insert_with(|| s.mark());
                if let Err(e) = s.check(mark) {
                    s.forget_waker(this.id, cx.waker());
                    return Poll::Ready(Err(e));
                }
                s.set_waker(this.id, cx.waker());
                Poll::Pending
            }
            None => Poll::Ready(Err(Error::Cancelled)),
        }
    }
}

// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const L: Priority = Priority::LOW;
    const N: Priority = Priority::NORMAL;
    const H: Priority = Priority::HIGH;

    fn held(a: &Arbiter, id: LeaseId) -> bool {
        matches!(a.state(id), Some(State::Held | State::Releasing))
    }

    #[test]
    fn single_owner_nests_at_once() {
        let mut a = Arbiter::new(40);
        let x = a.request(MAIN, Control::MOVE | Control::LOOK, N, 0);
        let y = a.request(MAIN, Control::LOOK | Control::HANDS, N, 0);
        assert!(held(&a, x) && held(&a, y));
        assert_eq!(a.take_changes().reset, Control::NONE);
        a.remove(x, 0);
        a.remove(y, 0);
        assert!(a.is_empty());
    }

    #[test]
    fn equal_priority_waits_and_gets_it_after_the_release() {
        let mut a = Arbiter::new(40);
        let x = a.request(1, Control::LOOK, N, 0);
        let y = a.request(2, Control::LOOK | Control::MOVE, N, 0);
        assert!(held(&a, x) && !held(&a, y));
        assert!(!a.asked(x));
        // MOVE is free but y is all-or-nothing
        assert_eq!(a.holder(Control::MOVE), None);
        a.take_changes();
        a.remove(x, 1);
        assert!(held(&a, y));
        let c = a.take_changes();
        assert_eq!(c.granted, vec![y]);
        assert_eq!(c.reset, Control::LOOK, "moved to another owner");
    }

    #[test]
    fn urgent_asks_then_forces() {
        let mut a = Arbiter::new(5);
        let x = a.request(1, Control::LOOK, L, 0);
        let y = a.request(2, Control::LOOK, Priority::URGENT, 0);
        assert!(a.asked(x) && !held(&a, y));
        // not safe: keeps it
        a.checkpoint(x, false, 1);
        assert!(held(&a, x) && a.usable(x));
        a.tick(4);
        assert!(held(&a, x));
        a.tick(5);
        assert!(held(&a, y) && !held(&a, x));
        assert!(!a.usable(x));
        a.remove(y, 6);
        assert!(
            held(&a, x) && !a.usable(x),
            "regained, not yet acknowledged"
        );
        a.acknowledge(x);
        assert!(a.usable(x));
    }

    #[test]
    fn yield_at_a_safe_checkpoint() {
        let mut a = Arbiter::new(40);
        let x = a.request(1, Control::MOVE | Control::LOOK, N, 0);
        let y = a.request(2, Control::LOOK, H, 0);
        a.take_changes();
        a.checkpoint(x, true, 1);
        assert!(held(&a, y));
        let c = a.take_changes();
        assert!(c.reset.contains(Control::MOVE | Control::LOOK), "{c:?}");
        // the lower one gets everything back after the higher one is done
        a.remove(y, 2);
        assert!(held(&a, x));
    }

    /// A hold-and-wait cycle: the owner that started waiting first asks the other one, which
    /// keeps its controls until its own safe checkpoint, or loses them `limit` ticks after
    /// the ask at the latest (whatever the priorities).
    #[test]
    fn hold_and_wait_cannot_deadlock() {
        for safe_point in [false, true] {
            let mut a = Arbiter::new(5);
            let x1 = a.request(1, Control::MOVE, N, 0);
            let y1 = a.request(2, Control::LOOK, N, 0);
            let x2 = a.request(1, Control::LOOK, N, 1); // 1 waits for 2
            let y2 = a.request(2, Control::MOVE, N, 2); // 2 waits for 1: 1 started first
            a.check_invariants();
            assert!(
                held(&a, x1) && held(&a, y1),
                "nothing taken at once: {a:#?}"
            );
            assert!(!held(&a, x2) && !held(&a, y2));
            assert!(
                a.asked(y1) && !a.asked(x1),
                "only the later waiter is asked"
            );
            if safe_point {
                a.checkpoint(y1, true, 3);
            } else {
                a.tick(6);
                assert!(held(&a, y1), "4 ticks after the ask");
                a.tick(7);
            }
            assert!(held(&a, x1) && held(&a, x2), "{a:#?}");
            assert!(!held(&a, y1) && !held(&a, y2));
            a.remove(x2, 8);
            a.remove(x1, 8);
            assert!(held(&a, y1) && held(&a, y2));
        }
    }

    /// The case of the review: the main task's walk holds MOVE | LOOK, a HIGH plugin waits
    /// for everything, and the main task asks for HANDS (free, but reserved for the plugin).
    /// The walk is asked (and may be forced after the limit, as it waits now itself), never
    /// taken at once; at its safe checkpoint it yields.
    #[test]
    fn deadlock_rule_asks_instead_of_taking() {
        let mut a = Arbiter::new(40);
        let walk = a.request(MAIN, Control::MOVE | Control::LOOK, N, 0);
        let eat = a.request(1, Control::ALL, H, 1);
        assert!(a.asked(walk) && !held(&a, eat));
        a.tick(100);
        assert!(held(&a, walk), "HIGH does not force");
        let tool = a.request(MAIN, Control::HANDS, N, 100);
        assert!(!held(&a, tool), "HANDS is reserved for the earlier waiter");
        assert!(held(&a, walk), "not taken at once");
        a.tick(139);
        assert!(
            held(&a, walk),
            "39 ticks after the main task started to wait"
        );
        a.checkpoint(walk, true, 139);
        assert!(held(&a, eat) && !held(&a, walk) && !held(&a, tool));
        a.remove(eat, 145);
        assert!(held(&a, walk) && held(&a, tool));
        // without a safe checkpoint: forced 40 ticks after the main task started to wait
        let mut a = Arbiter::new(40);
        let walk = a.request(MAIN, Control::MOVE | Control::LOOK, N, 0);
        let eat = a.request(1, Control::ALL, H, 1);
        let _tool = a.request(MAIN, Control::HANDS, N, 100);
        a.tick(139);
        assert!(held(&a, walk));
        a.tick(140);
        assert!(held(&a, eat) && !held(&a, walk));
    }

    /// Only an URGENT waiter takes by force; a HIGH one waits for a safe checkpoint or the
    /// release.
    #[test]
    fn only_urgent_forces() {
        let mut a = Arbiter::new(5);
        let x = a.request(MAIN, Control::MOVE, N, 0);
        let y = a.request(1, Control::MOVE, H, 0);
        a.tick(1000);
        assert!(held(&a, x) && a.asked(x) && !a.asked_urgently(x));
        let z = a.request(2, Control::MOVE, Priority::URGENT, 1000);
        assert!(a.asked_urgently(x));
        a.tick(1004);
        assert!(held(&a, x));
        a.tick(1005);
        assert!(held(&a, z) && !held(&a, x) && !held(&a, y));
    }

    #[test]
    fn earlier_waiter_is_not_overtaken() {
        let mut a = Arbiter::new(1000);
        let x = a.request(1, Control::MOVE, N, 0);
        let y = a.request(2, Control::MOVE | Control::LOOK, N, 0);
        let z = a.request(3, Control::LOOK, N, 0);
        assert!(
            held(&a, x) && !held(&a, y) && !held(&a, z),
            "LOOK is reserved by y"
        );
        a.remove(x, 1);
        assert!(held(&a, y) && !held(&a, z));
    }

    /// A grant releases the keys only when another owner wrote the control last (also
    /// without a lease: a fire-and-forget call or a raw closure), and says whose they were.
    #[test]
    fn grant_resets_keys_another_owner_wrote() {
        let mut a = Arbiter::new(40);
        // the main task pressed keys without a lease, then takes its own lease: unchanged
        a.note_write(MAIN, Control::MOVE);
        let x = a.request(MAIN, Control::MOVE | Control::LOOK, N, 0);
        let c = a.take_changes();
        assert_eq!(c.reset, Control::NONE);
        a.remove(x, 0);
        a.take_changes();
        // a plugin takes MOVE: the main task's keys go, and the hand-over names it
        let y = a.request(1, Control::MOVE, H, 1);
        assert!(held(&a, y));
        let c = a.take_changes();
        assert_eq!(c.reset, Control::MOVE);
        assert_eq!(c.from, [Some(MAIN), None, None, None]);
        a.remove(y, 2);
        a.take_changes();
        // nobody wrote HANDS yet: nothing to release
        let z = a.request(1, Control::HANDS, N, 3);
        assert!(held(&a, z));
        assert_eq!(a.take_changes().reset, Control::NONE);
    }

    /// An owner that holds the controls already nests at once, even while another owner
    /// waits for them (it takes nothing from anyone).
    #[test]
    fn nesting_is_not_held_up_by_a_waiter() {
        let mut a = Arbiter::new(40);
        let x = a.request(MAIN, Control::WINDOW, N, 0);
        let y = a.request(1, Control::WINDOW, N, 0);
        assert!(held(&a, x) && !held(&a, y));
        let z = a.request(MAIN, Control::WINDOW, N, 1);
        assert!(held(&a, z) && held(&a, x) && !held(&a, y), "{a:#?}");
        a.check_invariants();
        a.remove(z, 2);
        a.remove(x, 2);
        assert!(held(&a, y));
    }

    #[test]
    fn remove_owner_frees_its_controls() {
        let mut a = Arbiter::new(40);
        let x = a.request(1, Control::HANDS, N, 0);
        let y = a.request(2, Control::HANDS, N, 0);
        a.take_changes();
        a.remove_owner(1, 1);
        assert!(held(&a, y) && a.state(x).is_none());
        assert!(a.take_changes().reset.contains(Control::HANDS));
    }

    /// xorshift64*: a reproducible stream without a dependency.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// Whether an owner that holds controls waits for nothing (it runs and will release).
    fn runner(a: &Arbiter) -> Option<LeaseId> {
        a.entries
            .iter()
            .find(|h| {
                h.holds()
                    && !a
                        .entries
                        .iter()
                        .any(|e| e.owner == h.owner && e.state == State::Waiting)
            })
            .map(|h| h.id)
    }

    /// What one step may do to a holder.
    #[derive(Clone, Copy, PartialEq)]
    enum Step {
        /// A request, a removal, a release: takes nothing from anyone.
        Other,
        /// A checkpoint of a lease of `owner` that says `safe`.
        Checkpoint { owner: OwnerId, safe: bool },
        /// A tick (forces asks that may force and are `limit` ticks old).
        Tick,
    }

    /// Checks that `step` took controls only from an owner that gave them at its own safe
    /// checkpoint, or that stood under an ask that may force for at least `limit` ticks.
    fn check_takes(a: &Arbiter, before: &[Entry], step: Step, now: u64, seed: u64) {
        for b in before.iter().filter(|b| b.state == State::Held) {
            let lost = a
                .entries
                .iter()
                .any(|e| e.id == b.id && e.state == State::Waiting);
            if !lost {
                continue;
            }
            let own_checkpoint = matches!(step, Step::Checkpoint { owner, safe: true } if owner == b.owner)
                && before
                    .iter()
                    .any(|x| x.owner == b.owner && x.asked_since.is_some());
            let forced = step == Step::Tick
                && before.iter().any(|x| {
                    x.owner == b.owner
                        && x.state == State::Held
                        && x.force_since.is_some_and(|t| now - t >= a.limit)
                        // asked at least as long (an ask that may force is an ask)
                        && x.asked_since.is_some_and(|t| now - t >= a.limit)
                });
            assert!(
                own_checkpoint || forced,
                "seed {seed}: lease {} of owner {} taken without a safe checkpoint or \
                 {} ticks of a forcing ask: {before:#?} -> {:#?}",
                b.id,
                b.owner,
                a.limit,
                a.entries
            );
        }
    }

    /// Random owners request, release, yield and wait; after every step: one owner per
    /// control, no grantable waiter left waiting, each owner's lease either held whole or
    /// waiting whole, and no control taken from an owner except at its own safe checkpoint or
    /// after `limit` ticks of an ask that may force (an URGENT waiter, or the deadlock rule).
    /// While every holder waits, some holder is under an ask that may force (the cycle ends).
    /// At the end every owner stops asking for more and releases in turn, ticks passing while
    /// only a cycle is left: every waiter must be served (no deadlock, no lost waiter).
    #[test]
    fn randomized_invariants() {
        for seed in 1..400u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let mut a = Arbiter::new(1 + rng.below(6));
            let mut live: Vec<LeaseId> = Vec::new();
            let prios = [Priority::LOW, N, H, Priority::URGENT];
            let mut now = 0;
            for _ in 0..200 {
                let before = a.entries.clone();
                let mut step = Step::Other;
                match rng.below(6) {
                    0 | 1 => {
                        let owner = rng.below(4) as OwnerId;
                        let c = Control(1 + rng.below(15) as u8);
                        let p = prios[rng.below(4) as usize];
                        live.push(a.request(owner, c, p, now));
                    }
                    2 if !live.is_empty() => {
                        let i = rng.below(live.len() as u64) as usize;
                        a.remove(live.swap_remove(i), now);
                    }
                    3 if !live.is_empty() => {
                        let i = rng.below(live.len() as u64) as usize;
                        let safe = rng.below(2) == 0;
                        let owner = a.entries[a.find(live[i]).unwrap()].owner;
                        step = Step::Checkpoint { owner, safe };
                        a.checkpoint(live[i], safe, now);
                        a.acknowledge(live[i]);
                    }
                    4 => {
                        now += 1;
                        step = Step::Tick;
                        a.tick(now);
                    }
                    _ if !live.is_empty() => {
                        let i = rng.below(live.len() as u64) as usize;
                        a.begin_release(live[i]);
                        a.remove(live.swap_remove(i), now);
                    }
                    _ => {}
                }
                a.take_changes();
                a.check_invariants();
                check_takes(&a, &before, step, now, seed);
                // a hold-and-wait cycle is broken in time: when every holder waits, some
                // holder stands under an ask that may force
                let waiting = a.entries.iter().any(|e| e.state == State::Waiting);
                let holding = a.entries.iter().any(|e| e.state == State::Held);
                if waiting && holding && runner(&a).is_none() {
                    assert!(
                        a.entries.iter().any(|e| e.force_since.is_some()),
                        "seed {seed}: everyone waits and nothing will be forced: {:#?}",
                        a.entries
                    );
                }
            }
            // drain: release held leases of owners that do not wait, one at a time; with
            // none left, ticks pass until the forced take
            let mut guard = 0;
            while !a.is_empty() {
                guard += 1;
                assert!(guard < 10_000, "seed {seed}: no progress: {:#?}", a.entries);
                if let Some(id) = runner(&a) {
                    a.remove(id, now);
                } else {
                    let before = a.entries.clone();
                    for _ in 0..=a.limit {
                        now += 1;
                        a.tick(now);
                        a.take_changes();
                        a.check_invariants();
                        check_takes(&a, &before, Step::Tick, now, seed);
                        if runner(&a).is_some() {
                            break;
                        }
                    }
                    assert!(
                        runner(&a).is_some(),
                        "seed {seed}: deadlock: {:#?}",
                        a.entries
                    );
                }
                a.take_changes();
                a.check_invariants();
            }
        }
    }

    #[test]
    fn priority_order_among_waiters() {
        let mut a = Arbiter::new(1000);
        let x = a.request(1, Control::HANDS, Priority::URGENT, 0);
        let lo = a.request(2, Control::HANDS, L, 0);
        let hi = a.request(3, Control::HANDS, H, 0);
        a.remove(x, 1);
        assert!(held(&a, hi) && !held(&a, lo));
        a.remove(hi, 2);
        assert!(held(&a, lo));
    }

    #[test]
    fn debug_names() {
        assert_eq!(
            format!("{:?}", Control::MOVE | Control::HANDS),
            "MOVE | HANDS"
        );
        assert_eq!(format!("{:?}", Control::NONE), "NONE");
    }
}
