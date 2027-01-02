//! What the bot is walking ([`Bot::walk`]): the path finder's walks tell it once per tick, for
//! whoever wants to show it.
//!
//! A walk keeps its points behind an [`Arc`] and makes them anew only when its follower has
//! another path; in every other tick it only notes how far it is. The list has a lock of its
//! own, taken after the bot's state where both are needed, never the other way round.
#![cfg_attr(not(feature = "pathfinder"), allow(dead_code))]

use std::sync::{Arc, Mutex};

#[cfg(feature = "pathfinder")]
use ghast_pathfinder::{FollowStatus, Follower, Goal, MoveKind};

use crate::executor::{Bot, lock};

/// A walk of the path finder ([`Bot::goto`](crate::Bot) and its kin) as it was when
/// [`Bot::walk`] was called: the path the bot really follows, how far it is on it, and where it
/// is going. Cheap to clone (the points are shared).
///
/// ```no_run
/// # fn f(bot: ghast_ext::Bot) {
/// if let Some(walk) = bot.walk() {
///     let left = walk.points().len() - walk.done();
///     println!("{left} steps to go, then at {:?}", walk.points().last());
/// }
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct Walk {
    route: Arc<Route>,
    aim: Arc<Aim>,
    done: usize,
    planning: bool,
    paused: bool,
    entity: Option<i32>,
    /// One of the next two moves is a jump over a gap ([`Walks::jumping`]).
    jumping: bool,
}

/// The path of a walk.
#[derive(Debug, Default)]
struct Route {
    revision: u64,
    points: Vec<[f64; 3]>,
    /// Blocks to dig and to place, each with the index of the step that needs it.
    digs: Vec<(usize, [i32; 3])>,
    places: Vec<(usize, [i32; 3])>,
    partial: bool,
}

/// Where a walk goes.
#[derive(Debug)]
struct Aim {
    #[cfg(feature = "pathfinder")]
    goal: Goal,
    blocks: Vec<[i32; 3]>,
}

/// The blocks of `list` that steps from `done` on need.
fn ahead(list: &[(usize, [i32; 3])], done: usize) -> impl Iterator<Item = [i32; 3]> + '_ {
    list.iter().filter(move |b| b.0 >= done).map(|b| b.1)
}

impl Walk {
    /// The path: the middle of each step's block at the height of the feet, from where the bot
    /// stood when it took this path to its end. Empty while there is none: during the first
    /// plan, while the walk is paused, and while [`Bot::follow_path`](crate::Bot) stands within
    /// range.
    ///
    /// The bot may take another path on the way ([`Walk::revision`]): a longer one when it walked
    /// while the rest was planned, one around a block that is new. The new path begins where the
    /// bot is.
    #[must_use]
    pub fn points(&self) -> &[[f64; 3]] {
        &self.route.points
    }

    /// How many of the [`Walk::points`] the bot has reached, the first (where it stood)
    /// included; never more than there are. It can go back by one or two when the bot slips off a
    /// step.
    #[must_use]
    pub fn done(&self) -> usize {
        self.done
    }

    /// Another number whenever the [`Walk::points`] are others (none counts too), and for every
    /// walk: no need to compare the points. It says nothing about [`Walk::done`] or the goal.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.route.revision
    }

    /// The path ends before the goal: more of it is planned on the way (the goal lies beyond the
    /// loaded terrain or far off), or it leads as close as one gets.
    #[must_use]
    pub fn is_partial(&self) -> bool {
        self.route.partial
    }

    /// A plan is in progress; the bot stands, or walks the part of the way that is known.
    #[must_use]
    pub fn is_planning(&self) -> bool {
        self.planning
    }

    /// Another owner (a plugin that eats or fights) has the controls: the walk goes on with a new
    /// path once they are back.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// The blocks the bot is going to dig on the rest of the path, in order.
    pub fn digs(&self) -> impl Iterator<Item = [i32; 3]> + '_ {
        ahead(&self.route.digs, self.done)
    }

    /// The places where the bot is going to put a block on the rest of the path, in order.
    pub fn places(&self) -> impl Iterator<Item = [i32; 3]> + '_ {
        ahead(&self.route.places, self.done)
    }

    /// The goal. For [`Bot::follow_path`] it is the range around the block the entity is in.
    #[cfg(feature = "pathfinder")]
    #[must_use]
    pub fn goal(&self) -> &Goal {
        &self.aim.goal
    }

    /// The blocks the goal names, to show it: the block of a `Block`, `Near`, `GetToBlock` or
    /// `Reach`, those of all parts of an `AnyOf` or `AllOf`, and for `Xz` the block of the column at
    /// the height where the path ends (a guess until it is complete). Empty for goals that name no
    /// place (`Y`, `Away`, a custom one).
    #[must_use]
    pub fn goal_blocks(&self) -> &[[i32; 3]] {
        &self.aim.blocks
    }

    /// The entity that is followed ([`Bot::follow_path`](crate::Bot)); `None` for a walk to a goal.
    #[must_use]
    pub fn entity(&self) -> Option<i32> {
        self.entity
    }
}

/// The walks under way.
#[derive(Default)]
pub(crate) struct Walks(Mutex<List>);

#[derive(Default)]
struct List {
    /// The session that runs.
    session: Option<u64>,
    /// The last number given to a walk or a path.
    last: u64,
    all: Vec<Entry>,
}

struct Entry {
    id: u64,
    /// The player died: the walk is about to fail.
    dead: bool,
    /// The player came to another world, where the walk's places mean nothing: it is about to
    /// fail, unless it goes on there.
    lost: bool,
    walk: Walk,
}

/// Walks taken off the list, to be dropped where no lock is held (a goal of the user's may do
/// anything then).
#[must_use]
pub(crate) struct Gone(#[allow(dead_code)] Vec<Entry>);

impl Walks {
    /// Another session, or none.
    pub(crate) fn session(&self, session: Option<u64>) -> Gone {
        let mut l = lock(&self.0);
        l.session = session;
        Gone(std::mem::take(&mut l.all))
    }

    /// The player died, or respawned or changed the dimension, in this tick.
    pub(crate) fn lose(&self, died: bool) {
        for e in &mut lock(&self.0).all {
            e.dead |= died;
            e.lost = true;
        }
    }

    /// The last walk begun that is not paused, else the last.
    fn current(&self) -> Option<Walk> {
        let l = lock(&self.0);
        let mut there = l.all.iter().rev().filter(|e| !e.lost);
        let last = there.clone().next()?;
        let going = there.find(|e| !e.walk.paused);
        Some(going.unwrap_or(last).walk.clone())
    }

    /// Whether a walk is at a jump over a gap: in the air over it, on the run to it, or a move
    /// before that (the walks of this tick may come later in it). An item use that begins then
    /// takes the speed the jump was checked with.
    pub(crate) fn jumping(&self) -> bool {
        let l = lock(&self.0);
        l.all
            .iter()
            .any(|e| e.walk.jumping && !e.walk.paused && !e.lost)
    }

    fn number(&self) -> u64 {
        let mut l = lock(&self.0);
        l.last += 1;
        l.last
    }

    /// Notes the state of walk `id` in its session.
    fn put(&self, session: u64, id: u64, walk: &Walk) {
        let mut l = lock(&self.0);
        if l.session != Some(session) {
            return;
        }
        let old = if let Some(e) = l.all.iter_mut().find(|e| e.id == id) {
            e.lost &= e.dead || walk.paused;
            Some(std::mem::replace(&mut e.walk, walk.clone()))
        } else {
            l.all.push(Entry {
                id,
                dead: false,
                lost: false,
                walk: walk.clone(),
            });
            None
        };
        drop(l);
        drop(old);
    }

    fn remove(&self, id: u64) -> Gone {
        let mut l = lock(&self.0);
        let at = l.all.iter().position(|e| e.id == id);
        Gone(at.map(|i| l.all.remove(i)).into_iter().collect())
    }
}

/// Reads the bot's walk like [`Bot::walk`] without holding on to the bot: for an observer the
/// bot itself owns, such as a plugin's [`after_tick`](crate::Ext).
///
/// ```no_run
/// # fn f(bot: ghast_ext::Bot) {
/// let walks = bot.walk_reader();
/// drop(bot);
/// let going = walks.walk().is_some();
/// # }
/// ```
#[derive(Clone)]
pub struct WalkReader(Arc<Walks>);

impl WalkReader {
    /// See [`Bot::walk`].
    #[must_use]
    pub fn walk(&self) -> Option<Walk> {
        self.0.current()
    }
}

impl std::fmt::Debug for WalkReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("WalkReader").field(&self.walk()).finish()
    }
}

impl Bot {
    /// The walk in progress: what `goto`, `follow_path` and their variants (feature
    /// `pathfinder`) are doing in this or any other task of the bot, a plugin's included. `None`
    /// when none of them runs; it is there from a walk's first tick to its end, however it ends
    /// (arrived, failed, cancelled), and not in a world the player left meanwhile. Of several (one
    /// waits while a plugin walks) it is the one that is not paused.
    ///
    /// A walk that drives a `Follower` of its own does not show up here, nor do
    /// [`Bot::walk_straight_to`] and [`Bot::follow_straight`]. Reading it costs two locks and no
    /// allocation.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) {
    /// // the way it takes, once per path
    /// let mut seen = 0;
    /// loop {
    ///     if let Some(walk) = bot.walk().filter(|w| w.revision() != seen) {
    ///         seen = walk.revision();
    ///         println!("{} steps to {:?}", walk.points().len(), walk.goal_blocks());
    ///     }
    ///     bot.next_tick().await;
    /// }
    /// # }
    /// ```
    #[must_use]
    pub fn walk(&self) -> Option<Walk> {
        self.walk_reader().walk()
    }

    /// A handle that only reads [`Bot::walk`] and does not keep the bot's state alive.
    #[must_use]
    pub fn walk_reader(&self) -> WalkReader {
        WalkReader(self.lock().walks.clone())
    }
}

/// A walk's side of [`Bot::walk`]: the entry is there from the first [`Track::update`] until this
/// is dropped.
#[cfg(feature = "pathfinder")]
pub(crate) struct Track {
    walks: Arc<Walks>,
    session: u64,
    id: u64,
    /// The follower's [`Follower::path_changes`] the route was made at (`None`: without a path).
    seen: Option<u64>,
    walk: Walk,
}

#[cfg(feature = "pathfinder")]
impl Track {
    /// For a walk to `goal` (after `entity`) that is about to begin.
    pub(crate) fn new(bot: &Bot, goal: Goal, entity: Option<i32>) -> Track {
        let (walks, session, y) = {
            let s = bot.lock();
            (s.walks.clone(), s.session, s.snap.pose.pos.y)
        };
        let blocks = goal_blocks(&goal, y.floor() as i32);
        let route = Route {
            revision: walks.number(),
            ..Route::default()
        };
        Track {
            session,
            id: walks.number(),
            walks,
            seen: None,
            walk: Walk {
                route: Arc::new(route),
                aim: Arc::new(Aim { goal, blocks }),
                done: 0,
                planning: false,
                paused: false,
                entity,
                jumping: false,
            },
        }
    }

    /// The goal is this one now.
    pub(crate) fn aim(&mut self, goal: Goal, y: i32) {
        if self.walk.aim.goal != goal {
            let blocks = goal_blocks(&goal, y);
            self.walk.aim = Arc::new(Aim { goal, blocks });
        }
    }

    /// Notes what the follower does after its tick.
    pub(crate) fn update(&mut self, f: &Follower) {
        // (one that arrived keeps its path)
        let path = f.path().filter(|_| f.status() == FollowStatus::Moving);
        let seen = path.map(|_| f.path_changes());
        if self.seen != seen {
            self.seen = seen;
            let mut route = Route {
                revision: self.walks.number(),
                ..Route::default()
            };
            if let Some(p) = path {
                route.partial = p.partial;
                route.points = p.steps.iter().map(|s| s.target()).collect();
                for (i, s) in p.steps.iter().enumerate() {
                    route.digs.extend(s.dig.iter().map(|&b| (i, b)));
                    route.places.extend(s.place.map(|b| (i, b.pos)));
                }
                if let Some(end) = p.steps.last() {
                    let goal = &self.walk.aim.goal;
                    let blocks = goal_blocks(goal, end.pos[1]);
                    if blocks != self.walk.aim.blocks {
                        let goal = goal.clone();
                        self.walk.aim = Arc::new(Aim { goal, blocks });
                    }
                }
            }
            self.walk.route = Arc::new(route);
        }
        self.walk.done = path.map_or(0, |_| f.steps_done());
        self.walk.jumping = path.is_some_and(|p| {
            let mut next = p.steps.iter().skip(self.walk.done).take(2);
            next.any(|s| matches!(s.kind, MoveKind::Parkour { .. }))
        });
        self.walk.planning = f.is_planning();
        self.walk.paused = f.is_paused();
        self.walks.put(self.session, self.id, &self.walk);
    }
}

#[cfg(feature = "pathfinder")]
impl Drop for Track {
    fn drop(&mut self) {
        drop(self.walks.remove(self.id));
    }
}

/// See [`Walk::goal_blocks`]; `y`: the height for a goal without one.
#[cfg(feature = "pathfinder")]
fn goal_blocks(goal: &Goal, y: i32) -> Vec<[i32; 3]> {
    fn add(goal: &Goal, y: i32, out: &mut Vec<[i32; 3]>) {
        match goal {
            Goal::Block(b) | Goal::GetToBlock(b) => out.push(*b),
            Goal::Near { pos, .. } | Goal::Reach { pos, .. } => out.push(*pos),
            Goal::Xz { x, z } => out.push([*x, y, *z]),
            Goal::AnyOf(all) | Goal::AllOf(all) => all.iter().for_each(|g| add(g, y, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    add(goal, y, &mut out);
    out
}

#[cfg(all(test, feature = "pathfinder"))]
mod tests {
    use super::*;
    use ghast_pathfinder::{Config, FollowConfig, Pathfinder};

    fn follower() -> Follower {
        Follower::new(Pathfinder::new(Config::default()), FollowConfig::default())
    }

    fn bot() -> Bot {
        let bot = crate::Ext::new(|_| async { Ok(()) }).bot();
        let s = bot.lock();
        drop(s.walks.session(Some(s.session)));
        drop(s);
        bot
    }

    #[test]
    fn blocks_of_goals() {
        let of = |goal: Goal| goal_blocks(&goal, 70);
        assert_eq!(of(Goal::Xz { x: 1, z: 2 }), [[1, 70, 2]]);
        assert_eq!(of(Goal::reach([1, 2, 3])), [[1, 2, 3]]);
        assert!(of(Goal::Y(5)).is_empty());
        let both = Goal::AllOf(vec![Goal::Y(5), Goal::GetToBlock([1, 2, 3])]);
        let any = Goal::AnyOf(vec![Goal::Block([4, 5, 6]), both]);
        assert_eq!(of(any), [[4, 5, 6], [1, 2, 3]]);
    }

    /// A walk is listed from its first update to its drop, not in another session, and not in a
    /// world it was not made for.
    #[test]
    fn the_list() {
        let (bot, f) = (bot(), follower());
        let walks = bot.lock().walks.clone();
        let goal = |b: &Bot| b.walk().map(|w| w.goal().clone());
        let (a, b) = (Goal::Y(1), Goal::Y(2));
        let mut first = Track::new(&bot, a.clone(), None);
        assert_eq!(goal(&bot), None);
        first.update(&f);
        assert_eq!(goal(&bot), Some(a.clone()));
        let mut second = Track::new(&bot, b.clone(), None);
        second.update(&f);
        assert_eq!(goal(&bot), Some(b.clone()));
        let mut paused = follower();
        paused.pause_released();
        second.update(&paused);
        assert_eq!(goal(&bot), Some(a.clone()), "the one that goes on");
        first.update(&paused);
        assert_eq!(goal(&bot), Some(b), "the last");
        drop(second);
        // another world: only one that goes on there is back
        walks.lose(false);
        first.update(&paused);
        assert_eq!(goal(&bot), None);
        first.update(&f);
        assert_eq!(goal(&bot), Some(a));
        walks.lose(true);
        first.update(&f);
        assert_eq!(goal(&bot), None, "dead");
        drop(walks.session(None));
        first.update(&f);
        assert!(lock(&walks.0).all.is_empty());
        drop(walks.session(Some(7)));
        first.update(&f);
        assert!(
            lock(&walks.0).all.is_empty(),
            "a walk of the session before"
        );
    }
}
