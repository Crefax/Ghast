//! One page connection (or a recording) as the feed sees it.
//!
//! Columns go out nearest first under a flow-control window: the page ACKs the bytes it
//! received, at most `window` bytes of columns are unacknowledged, so a phone on a slow link is
//! never buried under a queue that delays the pose. The tick frame (shared with every stream)
//! always carries the reliable part (blocks, spawns, inventory …); its volatile part (pose,
//! moves) is dropped while the socket is backed up, and the page gets every entity's position
//! again once it caught up. One that is still further behind gets nothing more until it has read
//! what waits, and then everything as it is by then instead of all that happened since.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use bytes::Bytes;

use crate::feed::{ColumnSlot, Feed, Notice, TickFrames};
use crate::protocol::{Writer, s};
use crate::protocol2::{self as p2, channel};

/// Socket buffer above which the volatile part is dropped.
pub const SOFT_BUFFER: usize = 256 * 1024;
/// Socket buffer, besides a snapshot, above which a page of revision 2 gets nothing more until it
/// is below [`SOFT_BUFFER`] again, and then a new snapshot.
const BEHIND_BUFFER: usize = 1024 * 1024;
/// A page that is behind for this long is cut off.
const BEHIND_FOR: Duration = Duration::from_secs(150);
/// Socket buffer above which the page is cut off.
pub const HARD_BUFFER: usize = 8 * 1024 * 1024;
/// Columns being encoded for one stream at once. They are handed out once per client tick, so
/// this bounds the columns a page gets per tick.
const MAX_ENCODING: usize = 32;
/// Default unacknowledged column bytes in flight.
pub const DEFAULT_WINDOW: u64 = 384 * 1024;

/// Where a stream's frames go.
pub trait Out: Send {
    /// Queues a frame; false once closed.
    fn send(&mut self, frame: Bytes) -> bool;
    /// Bytes queued and not yet written to the socket.
    fn buffered(&self) -> usize;
    /// Still open.
    fn is_open(&self) -> bool;
    /// Closes at once (no close handshake: the page is too slow).
    fn terminate(&mut self);
}

struct Job {
    cx: i32,
    cz: i32,
    /// `None`: still encoding; `Some(None)`: not loaded.
    frame: Option<Option<Bytes>>,
    stale: bool,
}

/// One page (or recorder) stream.
pub struct PageStream {
    out: Box<dyn Out>,
    mode: String,
    /// What the page has, as it is now.
    loaded: HashSet<(i32, i32)>,
    /// What the page has, also of columns that changed since and will be sent again: until then it
    /// shows the old one.
    held: HashSet<(i32, i32)>,
    encoding: HashSet<(i32, i32)>,
    pending: VecDeque<Job>,
    queue: VecDeque<(i32, i32)>,
    center: Option<(i32, i32)>,
    sent: u64,
    acked: u64,
    window: u64,
    dropped: bool,
    /// Bytes of the last snapshot: they may wait without the page being behind.
    snapshot: usize,
    /// Since when the page is behind: it gets nothing until it caught up.
    pub(crate) behind: Option<Instant>,
    closed: bool,
    started: bool,
    /// `COLUMNS_DONE` was sent (once per RESET).
    done: bool,
    /// The channels the page wants ([`channel`]).
    want: u32,
    /// Those of them it did without before: the next tick tells it everything there is.
    fresh: u32,
    /// Bytes sent (all frames).
    pub bytes: u64,
}

impl PageStream {
    /// A stream over `out`; `window` = `u64::MAX` disables flow control (recordings).
    #[must_use]
    pub fn new(out: Box<dyn Out>, mode: &str, window: u64) -> Self {
        PageStream {
            out,
            mode: mode.to_string(),
            loaded: HashSet::new(),
            held: HashSet::new(),
            encoding: HashSet::new(),
            pending: VecDeque::new(),
            queue: VecDeque::new(),
            center: None,
            sent: 0,
            acked: 0,
            window,
            dropped: false,
            snapshot: 0,
            behind: None,
            closed: false,
            started: false,
            done: false,
            want: channel::ALL,
            fresh: 0,
            bytes: 0,
        }
    }

    /// Closed (by the page or for being too slow).
    #[must_use]
    pub fn closed(&self) -> bool {
        self.closed || !self.out.is_open()
    }

    /// Columns on the page, queued, unacknowledged bytes.
    #[must_use]
    pub fn stats(&self) -> (usize, usize, u64) {
        (
            self.loaded.len(),
            self.queue.len(),
            self.sent.saturating_sub(self.acked),
        )
    }

    fn send(&mut self, b: Bytes) {
        if self.closed || b.is_empty() {
            return;
        }
        let n = b.len() as u64;
        if self.out.send(b) {
            self.bytes += n;
        } else {
            self.closed = true;
        }
    }

    /// HELLO, the snapshot, then columns.
    pub fn start(&mut self, feed: &mut Feed) {
        self.started = true;
        let hello = feed.hello(&self.mode);
        self.send(hello);
        let snap = feed.snapshot();
        self.snapshot = snap.len();
        self.send(snap);
        self.pump(feed);
    }

    /// Ends the stream: a page connects again.
    pub(crate) fn end(&mut self) {
        self.closed = true;
        self.out.terminate();
    }

    /// Ends the wait of a page that was behind once it has read what it had: it gets a `RESET` and
    /// everything as it is now. One that takes too long is cut off.
    pub(crate) fn catch_up(&mut self, feed: &mut Feed) {
        let Some(since) = self.behind.filter(|_| !self.closed()) else {
            return;
        };
        if self.out.buffered() >= SOFT_BUFFER {
            if since.elapsed() > BEHIND_FOR {
                log::info!("[viewer] page does not catch up, closing");
                self.end();
            }
            return;
        }
        self.behind = None;
        self.dropped = false;
        self.fresh = 0; // (the snapshot has all of them)
        self.reset();
        let snap = feed.snapshot_of(self.want);
        self.snapshot = snap.len();
        self.send(snap);
        self.pump(feed);
    }

    /// Whether [`PageStream::start`] ran.
    #[must_use]
    pub fn started(&self) -> bool {
        self.started
    }

    /// A notice from the feed.
    pub fn notice(&mut self, n: Notice, feed: &mut Feed) {
        if self.behind.is_some() {
            return; // (it begins from nothing)
        }
        match n {
            Notice::Reset => self.reset(),
            Notice::ColumnChanged(cx, cz) => self.column_changed(cx, cz, feed),
            Notice::ColumnUnloaded(cx, cz) => self.column_unloaded(cx, cz),
        }
    }

    /// The channels this page wants.
    #[must_use]
    pub fn wants(&self) -> u32 {
        self.want
    }

    /// The page wants other channels. A new one begins with the next tick, however often a page
    /// changes its mind until then.
    pub fn want(&mut self, channels: u32) {
        let channels = channels & channel::ALL;
        self.fresh |= channels & !self.want;
        self.want = channels;
    }

    /// The shared tick frame: what this page wants of it.
    pub fn tick(&mut self, frames: &TickFrames, feed: &mut Feed) {
        if self.closed() {
            self.closed = true;
            return;
        }
        let buffered = self.out.buffered();
        if buffered > HARD_BUFFER {
            log::info!("[viewer] page too slow, closing");
            self.end();
            return;
        }
        if buffered < SOFT_BUFFER {
            self.snapshot = 0; // (read)
        }
        // (a recording has no window: it gets all there is)
        if self.behind.is_none()
            && buffered > BEHIND_BUFFER + self.snapshot
            && self.window != u64::MAX
            && feed.revision() >= p2::PROTOCOL
        {
            self.behind = Some(Instant::now());
        }
        if self.behind.is_some() {
            // (what this tick changed is in the snapshot)
            self.catch_up(feed);
            return;
        }
        let congested = buffered > SOFT_BUFFER;
        // (with what this tick changed: its patches are only for those who have the rest)
        let fresh = std::mem::take(&mut self.fresh) & self.want;
        let told = feed.panels_snapshot(fresh);
        let mut parts: Vec<&Bytes> = Vec::with_capacity(7);
        parts.extend(&frames.reliable);
        for (channel, frame) in [
            (channel::HUD, &frames.hud),
            (channel::SOCIAL, &frames.social),
        ] {
            parts.extend((frame.as_ref()).filter(|_| self.want & !fresh & channel != 0));
        }
        if !told.is_empty() {
            parts.push(&told);
        }
        let all;
        if congested {
            if frames.volatile.is_some() {
                self.dropped = true;
            }
        } else {
            if self.dropped {
                self.dropped = false;
                if let Some(a) = feed.all_moves() {
                    all = a;
                    parts.push(&all);
                }
            }
            parts.extend(&frames.volatile);
            parts.extend(frames.fx.as_ref().filter(|_| self.want & channel::FX != 0));
        }
        match parts.len() {
            0 => {}
            1 => {
                let b = parts[0].clone();
                self.send(b);
            }
            _ => {
                let mut joined = Vec::with_capacity(parts.iter().map(|p| p.len()).sum());
                for p in parts {
                    joined.extend_from_slice(p);
                }
                self.send(Bytes::from(joined));
            }
        }
        self.pump(feed);
    }

    /// The bot changed or left: RESET, everything is sent again.
    pub fn reset(&mut self) {
        let mut w = Writer::with_capacity(8);
        w.empty(s::RESET);
        self.send(Bytes::from(w.into_vec()));
        self.loaded.clear();
        self.held.clear();
        self.queue.clear();
        self.center = None;
        self.done = false;
        // columns of the old world still being encoded must not land in the new one
        for j in &mut self.pending {
            j.stale = true;
        }
    }

    fn in_range(&self, feed: &Feed, cx: i32, cz: i32) -> bool {
        let Some((bx, bz)) = feed.center() else {
            return false;
        };
        let vd = feed.config().view_distance;
        (cx - bx).abs() < vd && (cz - bz).abs() < vd
    }

    fn column_changed(&mut self, cx: i32, cz: i32, feed: &Feed) {
        if !self.in_range(feed, cx, cz) {
            return;
        }
        for j in &mut self.pending {
            if j.cx == cx && j.cz == cz {
                j.stale = true;
            }
        }
        self.loaded.remove(&(cx, cz));
        self.queue.retain(|&k| k != (cx, cz));
        self.queue.push_front((cx, cz));
    }

    fn column_unloaded(&mut self, cx: i32, cz: i32) {
        for j in &mut self.pending {
            if j.cx == cx && j.cz == cz {
                j.stale = true;
            }
        }
        self.loaded.remove(&(cx, cz));
        if !self.held.remove(&(cx, cz)) {
            return;
        }
        let mut w = Writer::with_capacity(16);
        let at = w.begin(s::UNLOAD);
        w.i32(cx).i32(cz);
        w.end(at);
        self.send(Bytes::from(w.into_vec()));
    }

    /// The page acknowledged `bytes` received so far.
    pub fn ack(&mut self, bytes: f64, feed: &mut Feed) {
        if bytes.is_finite() {
            let v = bytes.max(0.0).min(self.sent as f64) as u64;
            self.acked = self.acked.max(v);
        }
        self.pump(feed);
    }

    /// Sends what can go now (after an ACK, a tick or a finished encoding).
    pub fn pump(&mut self, feed: &mut Feed) {
        if self.behind.is_some() {
            return;
        }
        self.follow(feed);
        loop {
            self.drain(feed);
            if !self.flush(feed) {
                break;
            }
        }
        self.columns_done(feed);
    }

    /// Says once that every column in view was sent (revision 2).
    fn columns_done(&mut self, feed: &Feed) {
        let sent_all = self.queue.is_empty()
            && self.pending.is_empty()
            && self.center.is_some_and(|c| self.loaded.contains(&c));
        if self.done || !sent_all || feed.revision() < p2::PROTOCOL {
            return;
        }
        self.done = true;
        let mut w = Writer::with_capacity(8);
        p2::write_columns_done(&mut w, self.loaded.len());
        self.send(Bytes::from(w.into_vec()));
    }

    /// On a chunk change: unload what fell out of range, queue what came in (nearest first).
    fn follow(&mut self, feed: &Feed) {
        let Some((bx, bz)) = feed.center() else {
            return;
        };
        if self.center == Some((bx, bz)) {
            return;
        }
        self.center = Some((bx, bz));
        let mut w = Writer::with_capacity(64);
        let out: Vec<(i32, i32)> = self
            .held
            .iter()
            .copied()
            .filter(|&(x, z)| !self.in_range(feed, x, z))
            .collect();
        for (x, z) in out {
            self.loaded.remove(&(x, z));
            self.held.remove(&(x, z));
            let at = w.begin(s::UNLOAD);
            w.i32(x).i32(z);
            w.end(at);
        }
        if !w.is_empty() {
            self.send(Bytes::from(w.into_vec()));
        }
        let vd = feed.config().view_distance;
        let mut want: Vec<(i32, i32)> = Vec::new();
        for dx in -vd + 1..vd {
            for dz in -vd + 1..vd {
                let k = (bx + dx, bz + dz);
                if !self.loaded.contains(&k) {
                    want.push(k);
                }
            }
        }
        want.sort_by_key(|&(x, z)| {
            let (dx, dz) = (i64::from(x - bx), i64::from(z - bz));
            dx * dx + dz * dz
        });
        self.queue = want.into();
    }

    /// Whether the page can take another column.
    fn open(&self) -> bool {
        !self.closed
            && self.sent.saturating_sub(self.acked) < self.window
            && self.out.buffered() < SOFT_BUFFER
    }

    /// Asks for the next columns while the window is open.
    fn drain(&mut self, feed: &mut Feed) {
        while self.open() && self.encoding.len() < MAX_ENCODING {
            let Some((cx, cz)) = self.queue.pop_front() else {
                break;
            };
            let k = (cx, cz);
            if self.loaded.contains(&k)
                || self.encoding.contains(&k)
                || !self.in_range(feed, cx, cz)
            {
                continue;
            }
            if !feed.has_column(cx, cz) {
                continue; // queued again once the server sends it
            }
            self.encoding.insert(k);
            let frame = match feed.column(cx, cz) {
                ColumnSlot::Ready(f) => Some(Some(f)),
                ColumnSlot::Missing => Some(None),
                ColumnSlot::Pending => None,
            };
            self.pending.push_back(Job {
                cx,
                cz,
                frame,
                stale: false,
            });
        }
    }

    /// Sends the finished columns at the head of `pending`; returns whether any job ended.
    fn flush(&mut self, feed: &mut Feed) -> bool {
        let mut any = false;
        loop {
            // (a finished column waits here for the window: what is on its way delays the pose)
            let open = self.open() || self.closed;
            let Some(head) = self.pending.front_mut() else {
                break;
            };
            if !open && !head.stale {
                break;
            }
            if !head.stale && head.frame.is_none() {
                match feed.column(head.cx, head.cz) {
                    ColumnSlot::Ready(f) => head.frame = Some(Some(f)),
                    ColumnSlot::Missing => head.frame = Some(None),
                    ColumnSlot::Pending => break,
                }
            }
            let Some(job) = self.pending.pop_front() else {
                break;
            };
            any = true;
            let k = (job.cx, job.cz);
            self.encoding.remove(&k);
            if self.closed {
                continue;
            }
            let frame = job.frame.flatten();
            let current = frame
                .as_ref()
                .is_none_or(|f| feed.is_current(job.cx, job.cz, f));
            if job.stale || !current {
                // asked for again (drain skipped it while this job ran)
                if self.in_range(feed, job.cx, job.cz)
                    && !self.loaded.contains(&k)
                    && !self.queue.contains(&k)
                {
                    self.queue.push_front(k);
                }
                continue;
            }
            if let Some(f) = frame
                && self.in_range(feed, job.cx, job.cz)
                && !self.loaded.contains(&k)
            {
                self.sent += f.len() as u64;
                self.send(f);
                self.loaded.insert(k);
                self.held.insert(k);
            }
        }
        any
    }
}
