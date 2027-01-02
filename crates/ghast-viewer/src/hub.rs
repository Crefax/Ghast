//! The hub: a bot's feeds and the streams (pages, recordings) that read them.
//!
//! The bot's tick thread calls [`Hub::tick`] (through [`crate::Watched`]); page sockets call
//! [`Hub::ack`]; the column worker calls `Hub::finish`. Everything shares one mutex, which is
//! uncontended in practice (one bot thread, a few page tasks). With no stream attached,
//! [`Hub::tick`] only applies the few lasting-state packets and returns: no frames, no copies.
//!
//! There is a feed per wire revision, and only those somebody reads build frames.
//!
//! A panic in here is the viewer's own affair and never reaches the bot: the streams end (pages
//! connect again), the feeds start anew, and the viewer rests before it goes on (`Hub::guarded`).
//! (Unless the program is built with `panic = "abort"`: then nothing can catch it.)

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak, mpsc};

use ghast_client::connect::Socks5Proxy;

use crate::draw::Board;
use crate::feed::{BotView, ColumnJob, Encoded, Feed, FeedConfig, TickFrames};
use crate::skins::SkinStore;
use crate::stream::{Out, PageStream};

/// Id of a stream in the hub.
pub type StreamId = u64;

/// The wire revisions, by feed.
const REVISIONS: [u32; 2] = [1, 2];

/// Ticks the viewer rests after a panic, twice as many after each further one up to
/// [`MOST_REST`]: what made it panic is often still there.
const REST: u32 = 20;
const MOST_REST: u32 = 6000;
/// After so many ticks without another, a panic is forgotten.
const CALM: u32 = 12_000;

struct Stream {
    id: StreamId,
    /// The feed it reads.
    feed: usize,
    page: PageStream,
}

pub(crate) struct HubState {
    feeds: [Feed; REVISIONS.len()],
    /// The feeds an open stream reads.
    running: [bool; REVISIONS.len()],
    streams: Vec<Stream>,
    next: StreamId,
    /// Panics in a row, the ticks to rest because of the last one, and the ticks since.
    falls: u32,
    rest: u32,
    calm: u32,
}

/// See the module docs.
pub struct Hub {
    state: Mutex<HubState>,
    active: AtomicBool,
    /// What the streams together want ([`crate::protocol2::channel`]).
    wanted: AtomicU32,
    /// Pages watching (recordings are not counted).
    pub(crate) viewers: AtomicUsize,
    /// What the bot's program draws.
    pub(crate) board: Arc<Board>,
    worker: Mutex<Option<mpsc::Sender<(usize, ColumnJob)>>>,
    me: Weak<Hub>,
    /// Encode columns on the calling thread (tests).
    inline: bool,
}

impl HubState {
    /// Hands the frames of a feed to the streams that read it.
    fn send(&mut self, feed: usize, frames: &TickFrames) {
        let HubState { feeds, streams, .. } = self;
        for s in streams.iter_mut().filter(|s| s.feed == feed) {
            for n in &frames.notices {
                s.page.notice(*n, &mut feeds[feed]);
            }
            s.page.tick(frames, &mut feeds[feed]);
        }
    }

    fn page(&mut self, id: StreamId) -> Option<(&mut PageStream, &mut Feed)> {
        let s = self.streams.iter_mut().find(|s| s.id == id)?;
        Some((&mut s.page, &mut self.feeds[s.feed]))
    }
}

impl Hub {
    /// A hub for one bot. Skins are downloaded through `proxy`.
    pub(crate) fn new(
        cfg: &FeedConfig,
        skins: &Arc<SkinStore>,
        proxy: Option<&Socks5Proxy>,
        inline: bool,
    ) -> Arc<Hub> {
        let board = Arc::new(Board::default());
        let feeds = REVISIONS.map(|r| {
            let mut feed = Feed::new(cfg.clone(), Arc::clone(skins), r);
            feed.skin_proxy = proxy.cloned();
            feed.board = Arc::clone(&board);
            feed
        });
        Arc::new_cyclic(|me| Hub {
            state: Mutex::new(HubState {
                feeds,
                running: Default::default(),
                streams: Vec::new(),
                next: 1,
                falls: 0,
                rest: 0,
                calm: 0,
            }),
            active: AtomicBool::new(false),
            wanted: AtomicU32::new(0),
            viewers: AtomicUsize::new(0),
            board,
            worker: Mutex::new(None),
            me: me.clone(),
            inline,
        })
    }

    fn lock(&self) -> MutexGuard<'_, HubState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Does `work`. When it panics (`None`), every stream ends and the feeds begin anew: what is
    /// left of them may be half done.
    fn guarded<T>(&self, work: impl FnOnce(&mut HubState) -> T) -> Option<T> {
        let mut g = self.lock();
        if let Ok(done) = catch_unwind(AssertUnwindSafe(|| work(&mut g))) {
            return Some(done);
        }
        if g.falls == 0 {
            log::error!("[viewer] panicked: pages and recordings end, the bot goes on");
        } else {
            log::debug!("[viewer] panicked again");
        }
        g.rest = (REST << g.falls.min(16)).min(MOST_REST);
        g.falls += 1;
        g.calm = 0;
        for s in &mut g.streams {
            // (it may be the stream that panics)
            let _ = catch_unwind(AssertUnwindSafe(|| s.page.end()));
        }
        g.feeds.iter_mut().for_each(Feed::renew);
        g.running = Default::default();
        self.wanted.store(0, Ordering::Relaxed);
        self.active.store(false, Ordering::Relaxed);
        None
    }

    /// Whether any stream is attached (a feed runs).
    #[must_use]
    pub fn active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Attaches a stream of wire revision 1; it gets HELLO and the snapshot at once.
    pub fn add(&self, out: Box<dyn Out>, mode: &str, window: u64, viewer: bool) -> StreamId {
        self.add_revision(1, out, mode, window, viewer)
    }

    /// Attaches a stream of a wire revision (an unknown one: the newest).
    pub fn add_revision(
        &self,
        revision: u32,
        out: Box<dyn Out>,
        mode: &str,
        window: u64,
        viewer: bool,
    ) -> StreamId {
        let feed = (REVISIONS.iter().position(|&r| r == revision)).unwrap_or(REVISIONS.len() - 1);
        let id = {
            let mut g = self.lock();
            let id = g.next;
            g.next += 1;
            let page = PageStream::new(out, mode, window);
            g.streams.push(Stream { id, feed, page });
            id
        };
        if viewer {
            self.viewers.fetch_add(1, Ordering::Relaxed);
        }
        self.guarded(|g| {
            if let Some((page, feed)) = g.page(id) {
                page.start(feed);
            }
            self.settle(g);
        });
        id
    }

    /// Detaches a stream; returns its byte count. A feed goes idle with its last one.
    pub fn remove(&self, id: StreamId, viewer: bool) -> u64 {
        self.guarded(|g| {
            let Some(i) = g.streams.iter().position(|s| s.id == id) else {
                return 0;
            };
            let gone = g.streams.remove(i);
            if viewer {
                self.viewers.fetch_sub(1, Ordering::Relaxed);
            }
            self.settle(g);
            gone.page.bytes
        })
        .unwrap_or(0)
    }

    /// A page acknowledged bytes.
    pub fn ack(&self, id: StreamId, bytes: f64) {
        self.guarded(|g| {
            if let Some((page, feed)) = g.page(id) {
                page.ack(bytes, feed);
            }
        });
    }

    /// A page is there. One that is behind gets what it missed once it can take it, also while the
    /// bot has no ticks.
    pub(crate) fn alive(&self, id: StreamId) {
        self.guarded(|g| {
            if let Some((page, feed)) = g.page(id) {
                page.catch_up(feed);
            }
        });
    }

    /// What a page wants besides the world ([`crate::protocol2::channel`]), from the next tick on.
    pub fn want(&self, id: StreamId, channels: u32) {
        self.guarded(|g| {
            if let Some((page, _)) = g.page(id) {
                page.want(channels);
            }
            self.settle(g);
        });
    }

    /// Notes which feeds run and which channels somebody wants, by the streams that are open: one
    /// that ended by itself (a full recording, a page cut off) stays until its owner removes it.
    fn settle(&self, g: &mut HubState) {
        let (mut wanted, mut running) = (0, [false; REVISIONS.len()]);
        for s in g.streams.iter().filter(|s| !s.page.closed()) {
            wanted |= s.page.wants();
            running[s.feed] = true;
        }
        for (feed, (was, is)) in g.feeds.iter_mut().zip(g.running.iter().zip(&running)) {
            if *was && !is {
                feed.idle();
            }
        }
        g.running = running;
        self.wanted.store(wanted, Ordering::Relaxed);
        (self.active).store(running.contains(&true), Ordering::Relaxed);
    }

    /// The channels some page or recording wants (0: nobody watches).
    #[must_use]
    pub(crate) fn wanted(&self) -> u32 {
        self.wanted.load(Ordering::Relaxed)
    }

    /// One client tick of the bot (called by [`crate::Watched`] with the tick context).
    pub fn tick(&self, view: &dyn BotView) {
        let jobs = self.guarded(|g| {
            (self.board).tick(view.joined(), view.entity_id(), view.dimension());
            if g.rest > 0 {
                g.rest -= 1;
                g.feeds.iter_mut().for_each(|f| f.rest(view));
                return Vec::new();
            }
            if g.falls > 0 {
                g.calm += 1;
                if g.calm >= CALM {
                    g.falls = 0;
                }
            }
            if g.running.contains(&true) {
                self.settle(g);
            }
            let mut jobs = Vec::new();
            for i in 0..REVISIONS.len() {
                if !g.running[i] {
                    g.feeds[i].observe(view);
                    continue;
                }
                let read_by = g.streams.iter().filter(|s| s.feed == i && !s.page.closed());
                let wanted = read_by.fold(0, |all, s| all | s.page.wants());
                g.feeds[i].want(wanted);
                let frames = g.feeds[i].tick(view);
                g.send(i, &frames);
                jobs.extend(g.feeds[i].take_jobs(view).into_iter().map(|j| (i, j)));
            }
            jobs
        });
        let Some(jobs) = jobs else {
            // (not even for a tick is the bot out of the game)
            self.guarded(|g| g.feeds.iter_mut().for_each(|f| f.rest(view)));
            return;
        };
        self.dispatch(jobs);
    }

    /// The session ended (or the bot left the world): pages show `message`.
    pub fn session_ended(&self, message: &str) {
        self.board.end();
        self.guarded(|g| {
            for i in 0..REVISIONS.len() {
                let frames = g.feeds[i].session_ended(message);
                g.send(i, &frames);
            }
        });
    }

    /// Changes the status line (and the "not in game" message).
    pub fn set_status(&self, status: &str, message: &str) {
        self.guarded(|g| {
            for i in 0..REVISIONS.len() {
                let feed = &mut g.feeds[i];
                feed.set_status(status, message);
                if !feed.in_game() {
                    // no ticks run: send it now
                    let frames = TickFrames {
                        reliable: feed.take_reliable(),
                        ..TickFrames::default()
                    };
                    g.send(i, &frames);
                }
            }
        });
    }

    fn dispatch(&self, jobs: Vec<(usize, ColumnJob)>) {
        if jobs.is_empty() {
            return;
        }
        if self.inline {
            for (feed, j) in jobs {
                self.finish(feed, j.encode());
            }
            return;
        }
        let mut w = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut jobs = jobs.into_iter();
        while let Some(j) = jobs.next() {
            let sent = match w.as_ref() {
                Some(tx) => tx.send(j).map_err(|e| e.0),
                None => Err(j),
            };
            if let Err((feed, j)) = sent {
                // (re)start the worker and hand it the job
                let (tx, rx) = mpsc::channel::<(usize, ColumnJob)>();
                let me = self.me.clone();
                let ok = std::thread::Builder::new()
                    .name("viewer-columns".into())
                    .spawn(move || {
                        while let Ok((feed, j)) = rx.recv() {
                            let done = j.encode();
                            let Some(hub) = me.upgrade() else { return };
                            hub.finish(feed, done);
                        }
                    })
                    .is_ok();
                if !ok {
                    // no thread: encode here
                    drop(w);
                    for (feed, j) in std::iter::once((feed, j)).chain(jobs) {
                        self.finish(feed, j.encode());
                    }
                    return;
                }
                let _ = tx.send((feed, j));
                *w = Some(tx);
            }
        }
    }

    /// The columns to encode go there from now on, for a test that says when they are done.
    #[cfg(test)]
    pub(crate) fn hold_jobs(&self) -> mpsc::Receiver<(usize, ColumnJob)> {
        let (tx, rx) = mpsc::channel();
        *self.worker.lock().unwrap() = Some(tx);
        rx
    }

    /// An encoding finished.
    pub(crate) fn finish(&self, feed: usize, done: Encoded) {
        self.guarded(|g| {
            let HubState { feeds, streams, .. } = g;
            if feeds[feed].finish(done) {
                for s in streams.iter_mut().filter(|s| s.feed == feed) {
                    s.page.pump(&mut feeds[feed]);
                }
            }
        });
    }

    /// Streams attached (pages and recordings).
    #[must_use]
    pub fn streams(&self) -> usize {
        self.lock().streams.len()
    }

    /// Whether the bot is in a world.
    #[must_use]
    pub fn in_game(&self) -> bool {
        self.lock().feeds.iter().any(Feed::session_in_game)
    }
}

#[cfg(test)]
mod tests;
