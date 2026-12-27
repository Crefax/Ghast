//! The hub: a bot's feeds and the streams (pages, recordings) that read them.
//!
//! The bot's tick thread calls [`Hub::tick`] (through [`crate::Watched`]); page sockets call
//! [`Hub::ack`]; the column worker calls `Hub::finish`. Everything shares one mutex, which is
//! uncontended in practice (one bot thread, a few page tasks). With no stream attached,
//! [`Hub::tick`] only applies the few lasting-state packets and returns: no frames, no copies.
//!
//! There is a feed per wire revision, and only those somebody reads build frames.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak, mpsc};

use ghast_client::connect::Socks5Proxy;

use crate::feed::{BotView, ColumnJob, Encoded, Feed, FeedConfig, TickFrames};
use crate::skins::SkinStore;
use crate::stream::{Out, PageStream};

/// Id of a stream in the hub.
pub type StreamId = u64;

/// The wire revisions, by feed.
const REVISIONS: [u32; 2] = [1, 2];

struct Stream {
    id: StreamId,
    /// The feed it reads.
    feed: usize,
    page: PageStream,
}

pub(crate) struct HubState {
    feeds: [Feed; REVISIONS.len()],
    streams: Vec<Stream>,
    next: StreamId,
}

/// See the module docs.
pub struct Hub {
    state: Mutex<HubState>,
    active: AtomicBool,
    /// What the streams together want ([`crate::protocol2::channel`]).
    wanted: AtomicU32,
    /// Pages watching (recordings are not counted).
    pub(crate) viewers: AtomicUsize,
    worker: Mutex<Option<mpsc::Sender<(usize, ColumnJob)>>>,
    me: Weak<Hub>,
    /// Encode columns on the calling thread (tests).
    inline: bool,
}

impl Hub {
    /// A hub for one bot. Skins are downloaded through `proxy`.
    pub(crate) fn new(
        cfg: &FeedConfig,
        skins: &Arc<SkinStore>,
        proxy: Option<&Socks5Proxy>,
        inline: bool,
    ) -> Arc<Hub> {
        let feeds = REVISIONS.map(|r| {
            let mut feed = Feed::new(cfg.clone(), Arc::clone(skins), r);
            feed.skin_proxy = proxy.cloned();
            feed
        });
        Arc::new_cyclic(|me| Hub {
            state: Mutex::new(HubState {
                feeds,
                streams: Vec::new(),
                next: 1,
            }),
            active: AtomicBool::new(false),
            wanted: AtomicU32::new(0),
            viewers: AtomicUsize::new(0),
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
        let mut g = self.lock();
        let id = g.next;
        g.next += 1;
        let mut page = PageStream::new(out, mode, window);
        page.start(&mut g.feeds[feed]);
        g.streams.push(Stream { id, feed, page });
        self.note_wanted(&g.streams);
        self.active.store(true, Ordering::Relaxed);
        if viewer {
            self.viewers.fetch_add(1, Ordering::Relaxed);
        }
        drop(g);
        id
    }

    /// Detaches a stream; returns its byte count. A feed goes idle with its last one.
    pub fn remove(&self, id: StreamId, viewer: bool) -> u64 {
        let mut g = self.lock();
        let Some(i) = g.streams.iter().position(|s| s.id == id) else {
            return 0;
        };
        let gone = g.streams.remove(i);
        if viewer {
            self.viewers.fetch_sub(1, Ordering::Relaxed);
        }
        if g.streams.iter().all(|s| s.feed != gone.feed) {
            g.feeds[gone.feed].idle();
        }
        self.note_wanted(&g.streams);
        if g.streams.is_empty() {
            self.active.store(false, Ordering::Relaxed);
        }
        gone.page.bytes
    }

    /// A page acknowledged bytes.
    pub fn ack(&self, id: StreamId, bytes: f64) {
        let mut g = self.lock();
        let HubState { feeds, streams, .. } = &mut *g;
        if let Some(s) = streams.iter_mut().find(|s| s.id == id) {
            s.page.ack(bytes, &mut feeds[s.feed]);
        }
    }

    /// What a page wants besides the world ([`crate::protocol2::channel`]), from the next tick on.
    pub fn want(&self, id: StreamId, channels: u32) {
        let mut g = self.lock();
        if let Some(s) = g.streams.iter_mut().find(|s| s.id == id) {
            s.page.want(channels);
        }
        self.note_wanted(&g.streams);
    }

    /// The channels some stream wants, for [`Hub::wanted`].
    fn note_wanted(&self, streams: &[Stream]) {
        let all = streams.iter().fold(0, |all, s| all | s.page.wants());
        self.wanted.store(all, Ordering::Relaxed);
    }

    /// The channels some page or recording wants (0: nobody watches).
    #[must_use]
    pub(crate) fn wanted(&self) -> u32 {
        self.wanted.load(Ordering::Relaxed)
    }

    /// One client tick of the bot (called by [`crate::Watched`] with the tick context).
    pub fn tick(&self, view: &dyn BotView) {
        let mut g = self.lock();
        let HubState { feeds, streams, .. } = &mut *g;
        let mut jobs = Vec::new();
        for (i, feed) in feeds.iter_mut().enumerate() {
            if streams.iter().all(|s| s.feed != i) {
                feed.observe(view);
                continue;
            }
            let wanted =
                (streams.iter().filter(|s| s.feed == i)).fold(0, |a, s| a | s.page.wants());
            feed.want(wanted);
            let frames = feed.tick(view);
            for s in streams.iter_mut().filter(|s| s.feed == i) {
                for n in &frames.notices {
                    s.page.notice(*n, feed);
                }
                s.page.tick(&frames, feed);
            }
            jobs.extend(feed.take_jobs(view).into_iter().map(|j| (i, j)));
        }
        drop(g);
        self.dispatch(jobs);
    }

    /// The session ended (or the bot left the world): pages show `message`.
    pub fn session_ended(&self, message: &str) {
        let mut g = self.lock();
        let HubState { feeds, streams, .. } = &mut *g;
        for (i, feed) in feeds.iter_mut().enumerate() {
            let frames = feed.session_ended(message);
            for s in streams.iter_mut().filter(|s| s.feed == i) {
                for n in &frames.notices {
                    s.page.notice(*n, feed);
                }
                s.page.tick(&frames, feed);
            }
        }
    }

    /// Changes the status line (and the "not in game" message).
    pub fn set_status(&self, status: &str, message: &str) {
        let mut g = self.lock();
        let HubState { feeds, streams, .. } = &mut *g;
        for (i, feed) in feeds.iter_mut().enumerate() {
            feed.set_status(status, message);
            if !feed.in_game() {
                // no ticks run: send it now
                let frames = TickFrames {
                    reliable: feed.take_reliable(),
                    ..TickFrames::default()
                };
                for s in streams.iter_mut().filter(|s| s.feed == i) {
                    s.page.tick(&frames, feed);
                }
            }
        }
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

    /// An encoding finished.
    fn finish(&self, feed: usize, done: Encoded) {
        let mut g = self.lock();
        let HubState { feeds, streams, .. } = &mut *g;
        if feeds[feed].finish(done) {
            for s in streams.iter_mut().filter(|s| s.feed == feed) {
                s.page.pump(&mut feeds[feed]);
            }
        }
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
