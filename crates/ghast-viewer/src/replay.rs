//! Playing a recording to one page.
//!
//! The frames carry the bot's clock (POSE, TIME); they are rewritten onto the server's clock so
//! the page's interpolation and clock sync work as live: `t' = anchorWall + (t − start −
//! anchorRec) / speed`. Pausing stops the frames (the page freezes); seeking back resets the
//! page (RESET) and sends the state at the target at once, seeking ahead sends the gap's state
//! — both compacted by [`SeekCompactor`]. Recordings being played are read once and shared by
//! their pages (and kept 30 s after the last one left).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::mpsc;

use crate::feed::{asset_ref, now_ms};
use crate::protocol::{PROTOCOL, Writer, s};
use crate::record::{FRAME_IN_MEMORY, ReplayMeta, read_frames};
use crate::seek::le_u32;
use crate::stream::{Out, SOFT_BUFFER};

pub use crate::seek::SeekCompactor;

type Frames = Arc<Vec<(u32, Bytes)>>;

struct Loaded {
    key: (u64, Option<std::time::SystemTime>),
    frames: Frames,
    last: Instant,
}

static LOADED: Mutex<Option<HashMap<PathBuf, Loaded>>> = Mutex::new(None);
const KEEP: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(30)
};

/// The memory a recording may take (it is held whole): half of what is free. `None`: not known.
fn free_memory() -> Option<u64> {
    let all = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = all.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kb: u64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kb * 1024 / 2)
}

/// The frames of a recording, shared between pages (read again when the file changed: a
/// recording under way). `FileTooLarge` when they take more than `room`; `size` is what is known
/// of that before reading.
fn open_recording(file: &Path, size: u64, room: Option<u64>) -> std::io::Result<Frames> {
    let md = std::fs::metadata(file)?;
    let key = (md.len(), md.modified().ok());
    {
        let mut g = LOADED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let map = g.get_or_insert_with(HashMap::new);
        forget_unused(map);
        if let Some(l) = map.get_mut(file)
            && l.key == key
        {
            l.last = Instant::now();
            return Ok(Arc::clone(&l.frames));
        }
    }
    let room = room.or_else(free_memory).unwrap_or(u64::MAX);
    if size > room {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    let frames = Arc::new(read_frames(file, room)?);
    let mut g = LOADED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    g.get_or_insert_with(HashMap::new).insert(
        file.to_path_buf(),
        Loaded {
            key,
            frames: Arc::clone(&frames),
            last: Instant::now(),
        },
    );
    Ok(frames)
}

/// Drops the recordings no page plays and none left within [`KEEP`].
fn forget_unused(map: &mut HashMap<PathBuf, Loaded>) {
    map.retain(|_, l| Arc::strong_count(&l.frames) > 1 || l.last.elapsed() < KEEP);
}

/// A page stopped playing `file` (and holds its frames no more): they go [`KEEP`] later unless
/// a page plays them by then.
fn left(file: &Path) {
    let lock = || {
        LOADED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if let Some(l) = lock().as_mut().and_then(|m| m.get_mut(file)) {
        l.last = Instant::now();
    }
    // (without a runtime the next replay opened drops them)
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn(async move {
            tokio::time::sleep(KEEP).await;
            if let Some(m) = lock().as_mut() {
                forget_unused(m);
            }
        });
    }
}

/// What a replay's `HELLO` takes from the recording: the wire revision, the game and what it is
/// drawn with. They are in its first `HELLO`; one started before the bot joined names no game
/// there, but in the first `STATE` after the join.
fn recorded_hello(frames: &[(u32, Bytes)]) -> serde_json::Value {
    let first = |ty: u8, limit: usize, wanted: fn(&serde_json::Value) -> bool| {
        frames.iter().take(limit).find_map(|(_, f)| {
            crate::protocol::messages(f)
                .filter_map(Result::ok)
                .filter(|m| m.ty == ty)
                .filter_map(|m| serde_json::from_slice::<serde_json::Value>(m.body).ok())
                .find(wanted)
        })
    };
    let hello = first(s::HELLO, 16, |_| true).unwrap_or_default();
    let names_game = |j: &serde_json::Value| j.get("game").is_some();
    let game = if names_game(&hello) {
        hello.clone()
    } else {
        first(s::STATE, usize::MAX, |j| j.get("game").is_some()).unwrap_or_default()
    };
    let revision = hello["protocol"].as_u64().unwrap_or(u64::from(PROTOCOL));
    let mut out = serde_json::json!({
        "protocol": revision,
        "viewDistance": hello["viewDistance"].as_i64().unwrap_or(8),
    });
    if revision == u64::from(PROTOCOL) {
        out["version"] = "1.8.8".into();
        // (whatever the game was, revision 1 is drawn with 1.8.9's blocks)
        out["assets"] = asset_ref("1.8.9");
        for k in ["game", "drawnWith", "worldMinY"] {
            if let Some(v) = game.get(k) {
                out[k] = v.clone();
            }
        }
    } else if names_game(&game) {
        out["game"] = game["game"].clone();
        // where this build serves that data set
        out["assets"] = asset_ref(game["assets"]["id"].as_str().unwrap_or("1.8.9"));
    }
    out
}

/// When the recording started by the clock of its frames (its meta file may be lost).
fn recorded_start(frames: &[(u32, Bytes)]) -> Option<f64> {
    frames.iter().find_map(|(ms, f)| {
        crate::protocol::messages(f)
            .filter_map(Result::ok)
            .find(|m| m.ty == s::POSE || m.ty == s::TIME)
            .and_then(|m| Some(f64::from_le_bytes(m.body.get(..8)?.try_into().ok()?)))
            .map(|t| t - f64::from(*ms))
    })
}

/// How far the bot's clock may be from the time since the start, ms. A clock that was set during the
/// recording (a Pi has the time only once it has the network) is held at that; so is one that drifts,
/// without a jump.
const CLOCK_OFF: f64 = 100.0;

/// Page → replay commands.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum ReplayCmd {
    /// Clock ping (answered with PONG).
    Ping(f64),
    /// Speed (0 = paused) and seek target in ms (negative: none).
    Control { speed: f64, seek: f64 },
    /// The page left.
    Close,
}

/// One page watching a recording.
pub struct ReplayStream {
    out: Box<dyn Out>,
    meta: ReplayMeta,
    file: PathBuf,
    mode: String,
    from: f64,
    speed: f64,
    frames: Frames,
    duration: f64,
    next: usize,
    cursor: f64,
    anchor_wall: f64,
    anchor_rec: f64,
    /// Where the page asked to go (its last wish), not done yet.
    wanted: Option<f64>,
    /// The memory the recording may take; `None`: [`free_memory`].
    room: Option<u64>,
    status_at: f64,
    bytes: u64,
    closed: bool,
}

impl Drop for ReplayStream {
    fn drop(&mut self) {
        self.frames = Frames::default();
        left(&self.file);
    }
}

impl ReplayStream {
    /// A replay of `file` (described by `meta`) to `out`, starting at `from` ms at `speed`.
    #[must_use]
    pub fn new(
        out: Box<dyn Out>,
        meta: ReplayMeta,
        file: PathBuf,
        mode: &str,
        from: f64,
        speed: f64,
    ) -> Self {
        ReplayStream {
            out,
            meta,
            file,
            mode: mode.to_string(),
            from: if from.is_finite() { from } else { 0.0 },
            speed: if speed.is_finite() {
                speed.clamp(0.0, 32.0)
            } else {
                1.0
            },
            frames: Arc::new(Vec::new()),
            duration: 0.0,
            next: 0,
            cursor: 0.0,
            anchor_wall: 0.0,
            anchor_rec: 0.0,
            wanted: None,
            room: None,
            status_at: 0.0,
            bytes: 0,
            closed: false,
        }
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

    fn anchor(&mut self, rec: f64) {
        self.anchor_wall = now_ms();
        self.anchor_rec = rec;
        self.cursor = rec;
    }

    fn rec_now(&self) -> f64 {
        if self.speed > 0.0 {
            self.anchor_rec + (now_ms() - self.anchor_wall) * self.speed
        } else {
            self.anchor_rec
        }
    }

    /// Plays until the page leaves; returns the bytes sent.
    pub async fn run(mut self, mut cmds: mpsc::UnboundedReceiver<ReplayCmd>) -> u64 {
        let (file, room) = (self.file.clone(), self.room);
        let size = self.meta.raw + self.meta.frames * FRAME_IN_MEMORY;
        let read = tokio::task::spawn_blocking(move || open_recording(&file, size, room));
        let frames = match read.await {
            Ok(Ok(f)) => f,
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::FileTooLarge => {
                return self.refuse(size, cmds).await;
            }
            Ok(Err(e)) => {
                log::warn!("[viewer] replay {}: {e}", self.meta.name);
                self.out.terminate();
                return 0;
            }
            Err(_) => return 0,
        };
        self.duration = frames.last().map_or(0.0, |f| f64::from(f.0));
        self.frames = frames;
        // no meta file: the start is the name's, to the minute; the clock of the frames is another one
        if self.meta.frames == 0 && self.meta.clock.is_none() {
            self.meta.clock = recorded_start(&self.frames);
        }
        self.hello(recorded_hello(&self.frames));
        self.anchor(0.0);
        // what the page asked for meanwhile (one that comes back sends its controls at once)
        while let Ok(c) = cmds.try_recv() {
            match c {
                ReplayCmd::Close => return self.bytes,
                ReplayCmd::Ping(t) => self.pong(t),
                ReplayCmd::Control { speed, seek } => self.control(speed, seek),
            }
        }
        let from = self.wanted.take().unwrap_or(self.from);
        self.seek(from.clamp(0.0, self.duration)).await;
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = tick.tick() => self.pump().await,
                c = cmds.recv() => match c {
                    None | Some(ReplayCmd::Close) => break,
                    Some(ReplayCmd::Ping(t)) => self.pong(t),
                    Some(ReplayCmd::Control { speed, seek }) => {
                        self.control(speed, seek);
                        // (a seek tells when it is done)
                        if self.wanted.is_none() {
                            self.status(true);
                        }
                    }
                },
            }
            if self.closed || !self.out.is_open() {
                break;
            }
        }
        self.bytes
    }

    /// Says on the page why this recording of `size` bytes is not played, until the page leaves.
    async fn refuse(mut self, size: u64, mut cmds: mpsc::UnboundedReceiver<ReplayCmd>) -> u64 {
        // (0: the meta file is lost)
        let size = match size >> 20 {
            0 => String::new(),
            mb => format!(" ({mb} MB)"),
        };
        let message =
            format!("This recording{size} does not fit in the free memory of the bot's computer");
        log::warn!("[viewer] replay {}: {message}", self.meta.name);
        self.hello(serde_json::json!({ "protocol": crate::protocol2::PROTOCOL }));
        let mut w = Writer::with_capacity(256);
        let account = self.meta.account.as_str();
        w.json(
            s::STATE,
            &serde_json::json!({
                "inGame": false, "message": message, "status": "", "account": account,
            }),
        );
        self.send(Bytes::from(w.into_vec()));
        loop {
            match cmds.recv().await {
                None | Some(ReplayCmd::Close) => return self.bytes,
                Some(ReplayCmd::Ping(t)) => self.pong(t),
                Some(ReplayCmd::Control { .. }) => {}
            }
        }
    }

    /// `HELLO` with what it has of the recording's own.
    fn hello(&mut self, mut hello: serde_json::Value) {
        hello["account"] = self.meta.account.as_str().into();
        hello["mode"] = self.mode.as_str().into();
        hello["now"] = now_ms().into();
        hello["build"] = crate::assets::page_build().into();
        hello["replay"] = serde_json::json!({
            "name": self.meta.name, "start": self.meta.start, "duration": self.duration,
        });
        let mut w = Writer::with_capacity(256);
        w.json(s::HELLO, &hello);
        self.send(Bytes::from(w.into_vec()));
    }

    fn pong(&mut self, t: f64) {
        // (for a page that takes nothing the answers would pile up)
        if self.congested(0) {
            return;
        }
        let mut w = Writer::with_capacity(24);
        let at = w.begin(s::PONG);
        w.f64(t).f64(now_ms());
        w.end(at);
        self.send(Bytes::from(w.into_vec()));
    }

    fn control(&mut self, speed: f64, seek: f64) {
        if speed.is_finite() {
            let rec = self.rec_now();
            self.speed = speed.clamp(0.0, 32.0);
            self.anchor(rec.min(self.duration));
        }
        // the next pump seeks, once the page took what is queued
        if seek.is_finite() && seek >= 0.0 {
            self.wanted = Some(seek.min(self.duration));
        }
    }

    async fn seek(&mut self, to: f64) {
        let back = to < self.cursor || self.next == 0;
        if back {
            let mut w = Writer::with_capacity(8);
            w.empty(s::RESET);
            self.send(Bytes::from(w.into_vec()));
            self.next = 0;
        }
        // compacting minutes of frames takes a while: off the async threads
        let frames = Arc::clone(&self.frames);
        let start = self.next;
        let (msgs, next) = tokio::task::spawn_blocking(move || {
            let mut c = SeekCompactor::new(back);
            let mut i = start;
            while i < frames.len() && f64::from(frames[i].0) <= to {
                c.add(&frames[i].1);
                i += 1;
            }
            // the time of the frame a message with a clock (the last of its type) came in
            let timed = |m: Bytes| {
                let clocked = m.first().filter(|t| **t == s::POSE || **t == s::TIME);
                let ms = clocked.and_then(|ty| {
                    let has = |f: &Bytes| {
                        crate::protocol::messages(f)
                            .map_while(Result::ok)
                            .any(|m| m.ty == *ty)
                    };
                    let (ms, _) = frames[start..i].iter().rev().find(|(_, f)| has(f))?;
                    Some(*ms)
                });
                (ms, m)
            };
            (c.take().into_iter().map(timed).collect(), i)
        })
        .await
        .unwrap_or((Vec::new(), start));
        self.next = next;
        self.anchor(to);
        let mut part: Vec<u8> = Vec::new();
        for (ms, m) in msgs {
            let m = if let Some(ms) = ms {
                match self.rewrite(ms, &m) {
                    Some(b) => b,
                    None => continue,
                }
            } else {
                m
            };
            part.extend_from_slice(&m);
            if part.len() > SOFT_BUFFER {
                self.send(Bytes::from(std::mem::take(&mut part)));
            }
        }
        if !part.is_empty() {
            self.send(Bytes::from(part));
        }
        self.status(true);
    }

    /// Whether the page has enough to take for now.
    fn congested(&self, more: usize) -> bool {
        self.out.buffered() + more > SOFT_BUFFER
    }

    async fn pump(&mut self) {
        if self.closed {
            return;
        }
        if let Some(to) = self.wanted {
            // (the clock does not matter meanwhile: the seek sets it)
            if !self.congested(0) {
                self.wanted = None;
                self.seek(to).await;
            }
            return;
        }
        let mut t = self.duration.min(self.rec_now());
        let mut out: Vec<u8> = Vec::new();
        let mut held = false;
        while let Some((ms, f)) = self.frames.get(self.next)
            && f64::from(*ms) <= t
        {
            if self.congested(out.len()) {
                held = true;
                break;
            }
            if let Some(b) = self.rewrite(*ms, f) {
                out.extend_from_slice(&b);
            }
            self.next += 1;
        }
        if held {
            // a slow page: the recording waits for it instead of piling up in memory
            t = self.cursor.max(f64::from(self.frames[self.next].0));
        }
        if !out.is_empty() {
            self.send(Bytes::from(out));
        }
        if held {
            self.anchor(t);
            return;
        }
        self.cursor = t;
        if t >= self.duration && self.speed > 0.0 {
            // the end: stand still there
            self.anchor_rec = self.duration;
            self.speed = 0.0;
            self.status(true);
        }
        self.status(false);
    }

    /// The frame of `ms` with its clock fields on the playback clock; `None` when only HELLO is
    /// left.
    fn rewrite(&self, ms: u32, frame: &Bytes) -> Option<Bytes> {
        let mut out = frame.to_vec();
        // (paused: as far apart as they were)
        let speed = if self.speed > 0.0 { self.speed } else { 1.0 };
        let ms = f64::from(ms);
        let start = self.meta.clock.unwrap_or(self.meta.start);
        let map = |t: f64| {
            let rec = ms + (t - start - ms).clamp(-CLOCK_OFF, CLOCK_OFF);
            self.anchor_wall + (rec - self.anchor_rec) / speed
        };
        let mut keep = false;
        let mut pos = 0usize;
        while pos + 5 <= out.len() {
            let ty = out[pos];
            let len = le_u32(&out, pos + 1) as usize;
            let body = pos + 5;
            if body + len > out.len() {
                break;
            }
            if ty == s::HELLO {
                // an unknown type: the page skips it
                out[pos..body + len].fill(0);
                out[pos] = 0xff;
            } else {
                keep = true;
                if (ty == s::POSE || ty == s::TIME) && len >= 8 {
                    let t = f64::from_le_bytes(out[body..body + 8].try_into().unwrap_or_default());
                    out[body..body + 8].copy_from_slice(&map(t).to_le_bytes());
                }
            }
            pos = body + len;
        }
        keep.then(|| Bytes::from(out))
    }

    fn status(&mut self, force: bool) {
        let t = now_ms();
        // (a page with a lot to take first is told by a later `pump`)
        if self.congested(0) || !force && t - self.status_at < 250.0 {
            return;
        }
        self.status_at = t;
        let mut w = Writer::with_capacity(40);
        let at = w.begin(s::REPLAY);
        // (with a seek to come, where it goes: not once more where the page was)
        let at_ms = self.wanted.unwrap_or_else(|| self.rec_now());
        w.f64(self.duration.min(at_ms))
            .f64(self.duration)
            .f32(self.speed as f32)
            .f64(self.meta.start);
        w.end(at);
        self.send(Bytes::from(w.into_vec()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::messages;

    fn msg(ty: u8, f: impl FnOnce(&mut Writer)) -> Vec<u8> {
        let mut w = Writer::default();
        let at = w.begin(ty);
        f(&mut w);
        w.end(at);
        w.into_vec()
    }

    /// A page that takes everything.
    struct Page;

    impl Out for Page {
        fn send(&mut self, _: Bytes) -> bool {
            true
        }
        fn buffered(&self) -> usize {
            0
        }
        fn is_open(&self) -> bool {
            true
        }
        fn terminate(&mut self) {}
    }

    #[tokio::test]
    async fn a_closed_replay_leaves_memory() {
        let dir = std::env::temp_dir().join(format!("ghast-replay-cache-{}", std::process::id()));
        let viewer = crate::Viewer::new_inline(crate::ViewerConfig::new("Bot"));
        let meta = crate::record::FeedRecorder::start(&viewer, &dir).stop();
        let file = dir.join(format!("{}.rec", meta.name));
        let kept = || {
            let g = LOADED.lock().unwrap();
            g.as_ref().is_some_and(|m| m.contains_key(&file))
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let page = ReplayStream::new(Box::new(Page), meta, file.clone(), "fp", 0.0, 1.0);
        let run = tokio::spawn(page.run(rx));
        // watched for longer than the frames are kept after it
        tokio::time::sleep(KEEP * 3).await;
        assert!(kept());
        tx.send(ReplayCmd::Close).unwrap();
        run.await.unwrap();
        assert!(kept(), "for the next page");
        tokio::time::sleep(KEEP * 3).await;
        assert!(!kept(), "no page came");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A page that sends and takes nothing does not fill the bot's memory.
    #[tokio::test]
    async fn answers_do_not_pile_up() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        /// What waits for the page.
        #[derive(Clone, Default)]
        struct Stuck(Arc<AtomicUsize>);
        impl Out for Stuck {
            fn send(&mut self, b: Bytes) -> bool {
                self.0.fetch_add(b.len(), Ordering::Relaxed);
                true
            }
            fn buffered(&self) -> usize {
                self.0.load(Ordering::Relaxed)
            }
            fn is_open(&self) -> bool {
                true
            }
            fn terminate(&mut self) {}
        }
        let dir = std::env::temp_dir().join(format!("ghast-replay-stuck-{}", std::process::id()));
        let viewer = crate::Viewer::new_inline(crate::ViewerConfig::new("Bot"));
        let meta = crate::record::FeedRecorder::start(&viewer, &dir).stop();
        let file = dir.join(format!("{}.rec", meta.name));
        let (tx, rx) = mpsc::unbounded_channel();
        // (either alone is several times the limit)
        for i in 0..50_000 {
            tx.send(ReplayCmd::Ping(f64::from(i))).unwrap();
            let (speed, seek) = (0.0, -1.0);
            tx.send(ReplayCmd::Control { speed, seek }).unwrap();
        }
        tx.send(ReplayCmd::Close).unwrap();
        let page = Stuck::default();
        let replay = ReplayStream::new(Box::new(page.clone()), meta, file, "fp", 0.0, 0.0);
        replay.run(rx).await;
        let queued = page.buffered();
        assert!(
            (SOFT_BUFFER..SOFT_BUFFER + 1000).contains(&queued),
            "{queued} bytes"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A page on a link that takes only what the test lets through.
    #[derive(Clone, Default)]
    struct SlowPage(Arc<Mutex<Vec<Bytes>>>);

    impl SlowPage {
        /// Lets everything queued through.
        fn take(&self) -> Vec<Bytes> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl Out for SlowPage {
        fn send(&mut self, b: Bytes) -> bool {
            self.0.lock().unwrap().push(b);
            true
        }
        fn buffered(&self) -> usize {
            self.0.lock().unwrap().iter().map(Bytes::len).sum()
        }
        fn is_open(&self) -> bool {
            true
        }
        fn terminate(&mut self) {}
    }

    /// A slow page holds the replay back instead of having the rest of it queued, and of the
    /// seeks it asked for meanwhile only the last one is made. Nothing is lost by it.
    #[tokio::test]
    async fn a_slow_page_holds_the_replay() {
        use std::io::Write as _;
        const FRAME: usize = 10_000;
        // 8 s, 8 MB: every frame an unknown message with its number
        let dir = std::env::temp_dir().join(format!("ghast-replay-slow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("2026-01-01_00-00.rec");
        let mut gz = flate2::write::GzEncoder::new(
            std::fs::File::create(&file).unwrap(),
            flate2::Compression::fast(),
        );
        for i in 0..800u32 {
            let f = msg(0xf0, |w| {
                w.u32(i).bytes(&[0; FRAME - 9]);
            });
            gz.write_all(&(i * 10).to_le_bytes()).unwrap();
            gz.write_all(&(f.len() as u32).to_le_bytes()).unwrap();
            gz.write_all(&f).unwrap();
        }
        gz.finish().unwrap();
        let meta = ReplayMeta {
            name: "2026-01-01_00-00".into(),
            account: "Bot".into(),
            start: 0.0,
            clock: None,
            end: None,
            bytes: 0,
            raw: 0,
            frames: 800,
            note: None,
        };
        /// The numbers of the frames, and the position last told.
        fn read(got: &[Bytes]) -> (Vec<u32>, f64) {
            let (mut n, mut at) = (Vec::new(), -1.0);
            for m in got.iter().flat_map(|b| messages(b)).map(Result::unwrap) {
                match m.ty {
                    0xf0 => n.push(le_u32(m.body, 0)),
                    s::REPLAY => at = f64::from_le_bytes(m.body[..8].try_into().unwrap()),
                    s::RESET => n.clear(),
                    _ => {}
                }
            }
            (n, at)
        }
        let wait = |ms| tokio::time::sleep(Duration::from_millis(ms));

        let page = SlowPage::default();
        let (tx, rx) = mpsc::unbounded_channel();
        let run = ReplayStream::new(Box::new(page.clone()), meta, file, "fp", 0.0, 32.0).run(rx);
        let run = tokio::spawn(run);
        wait(800).await;
        let queued = page.buffered();
        assert!(queued > 0 && queued < 2 << 20, "{queued} bytes queued");

        // back to 2 s (2 MB of state), again and again, last to 1 s
        for i in 0..20 {
            let seek = if i == 19 { 1000.0 } else { 2000.0 };
            tx.send(ReplayCmd::Control { speed: 32.0, seek }).unwrap();
            wait(5).await;
        }
        wait(200).await;
        let queued = page.buffered();
        assert!(queued < 2 << 20, "{queued} bytes queued by seeks");

        // the page catches up: the last seek, then the rest up to the end
        page.take();
        let mut got = Vec::new();
        let end = Instant::now() + Duration::from_secs(20);
        while read(&got).1 < 7990.0 && Instant::now() < end {
            wait(20).await;
            got.extend(page.take());
        }
        let resets = got.iter().flat_map(|b| messages(b));
        let resets = resets.filter(|m| m.as_ref().is_ok_and(|m| m.ty == s::RESET));
        assert_eq!(resets.count(), 1);
        assert_eq!(read(&got).0, (0..800).collect::<Vec<_>>());
        tx.send(ReplayCmd::Close).unwrap();
        run.await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A recording of 10 s, a POSE every 50 ms and a TIME every second; the bot's clock starts at
    /// `START` and is set forward by an hour after 4 s.
    fn stepped(name: &str) -> (PathBuf, ReplayMeta) {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("ghast-replay-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("2026-01-01_00-00.rec");
        let mut gz = flate2::write::GzEncoder::new(
            std::fs::File::create(&file).unwrap(),
            flate2::Compression::fast(),
        );
        for i in 0..200u32 {
            let ms = i * 50;
            let t = START + f64::from(ms) + if ms < 4000 { 0.0 } else { 3_600_000.0 };
            let clocked = |ty| {
                msg(ty, |w| {
                    w.f64(t).u32(ms);
                })
            };
            let mut f = clocked(s::POSE);
            if ms % 1000 == 0 {
                f.extend(clocked(s::TIME));
            }
            gz.write_all(&ms.to_le_bytes()).unwrap();
            gz.write_all(&(f.len() as u32).to_le_bytes()).unwrap();
            gz.write_all(&f).unwrap();
        }
        gz.finish().unwrap();
        let meta = ReplayMeta {
            name: "2026-01-01_00-00".into(),
            account: "Bot".into(),
            start: START,
            clock: None,
            end: None,
            bytes: 0,
            raw: 0,
            frames: 200,
            note: None,
        };
        (file, meta)
    }

    const START: f64 = 1000.0;

    /// The clock of a Pi is set once it has the network: its recording goes on evenly.
    #[tokio::test]
    async fn a_clock_set_during_the_recording_does_not_show() {
        let (file, meta) = stepped("clock");
        let page = SlowPage::default();
        let (tx, rx) = mpsc::unbounded_channel();
        let out = Box::new(page.clone());
        let run = ReplayStream::new(out, meta, file.clone(), "fp", 3000.0, 4.0).run(rx);
        let run = tokio::spawn(run);
        // over the step, then a jump behind it
        for seek in [None, Some(7300.0)] {
            if let Some(seek) = seek {
                page.take();
                tx.send(ReplayCmd::Control { speed: 1.0, seek }).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            let now = now_ms();
            let got = page.take();
            let mut seen = 0;
            for m in got.iter().flat_map(|b| messages(b)).map(Result::unwrap) {
                if m.ty != s::POSE && m.ty != s::TIME {
                    continue;
                }
                seen += 1;
                let t = f64::from_le_bytes(m.body[..8].try_into().unwrap());
                // (after a jump the last TIME is up to 1 s old)
                assert!((now - 1700.0..now + 200.0).contains(&t), "{} off", t - now);
            }
            assert!(seen > 5, "{seen}");
        }
        tx.send(ReplayCmd::Close).unwrap();
        run.await.unwrap();
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    /// What a seek sends to a paused page is as old as it was in the recording. (`speed=0` in the
    /// page's address: paused from the start.)
    #[tokio::test]
    async fn times_sent_while_paused_are_near() {
        let (file, meta) = stepped("paused");
        let page = SlowPage::default();
        let (tx, rx) = mpsc::unbounded_channel();
        let out = Box::new(page.clone());
        // the last POSE is 40 ms old there, the last TIME 990 ms
        let run = ReplayStream::new(out, meta, file.clone(), "fp", 2990.0, 0.0).run(rx);
        let before = now_ms();
        let run = tokio::spawn(run);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let after = now_ms();
        let got = page.take();
        let mut seen = Vec::new();
        for m in got.iter().flat_map(|b| messages(b)).map(Result::unwrap) {
            let age = match m.ty {
                s::POSE => 40.0,
                s::TIME => 990.0,
                _ => continue,
            };
            let t = f64::from_le_bytes(m.body[..8].try_into().unwrap()) + age;
            assert!(
                (before - 1.0..after + 1.0).contains(&t),
                "{} off",
                t - after
            );
            seen.push(m.ty);
        }
        seen.sort_unstable();
        assert_eq!(seen, [s::POSE, s::TIME], "it stands still");
        tx.send(ReplayCmd::Close).unwrap();
        run.await.unwrap();
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    /// The frames go by a clock of their own: one that is an hour off from the computer's when the
    /// recording starts moves nothing.
    #[tokio::test]
    async fn the_clock_of_the_frames_is_not_the_computers() {
        let (file, mut meta) = stepped("wire");
        // (4 s in, by which `stepped` is an hour ahead)
        meta.clock = Some(START + 3_600_000.0);
        let page = SlowPage::default();
        let (tx, rx) = mpsc::unbounded_channel();
        let out = Box::new(page.clone());
        let run = ReplayStream::new(out, meta, file.clone(), "fp", 5990.0, 0.0).run(rx);
        let before = now_ms();
        let run = tokio::spawn(run);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let after = now_ms();
        let got = page.take().concat();
        let m = messages(&got).map(Result::unwrap);
        let pose = m.filter(|m| m.ty == s::POSE).last().unwrap();
        let t = f64::from_le_bytes(pose.body[..8].try_into().unwrap()) + 40.0;
        assert!(
            (before - 1.0..after + 1.0).contains(&t),
            "{} off",
            t - after
        );
        tx.send(ReplayCmd::Close).unwrap();
        run.await.unwrap();
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    /// Without its meta file a recording began when its name says; its frames go by their own clock.
    #[tokio::test]
    async fn without_the_meta_file_the_name_says_when_it_began() {
        let (file, mut meta) = stepped("lost");
        let named = 1_767_225_600_000.0; // 2026-01-01 00:00
        (meta.start, meta.frames) = (named, 0);
        let page = SlowPage::default();
        let (tx, rx) = mpsc::unbounded_channel();
        let out = Box::new(page.clone());
        let run = ReplayStream::new(out, meta, file.clone(), "fp", 2990.0, 0.0).run(rx);
        let before = now_ms();
        let run = tokio::spawn(run);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let after = now_ms();
        let got = page.take().concat();
        let all: Vec<_> = messages(&got).map(Result::unwrap).collect();
        let hello = all.iter().find(|m| m.ty == s::HELLO).unwrap();
        let hello: serde_json::Value = serde_json::from_slice(hello.body).unwrap();
        assert_eq!(hello["replay"]["start"], named);
        let pose = all.iter().rfind(|m| m.ty == s::POSE).unwrap();
        let t = f64::from_le_bytes(pose.body[..8].try_into().unwrap()) + 40.0;
        assert!(
            (before - 1.0..after + 1.0).contains(&t),
            "{} off",
            t - after
        );
        tx.send(ReplayCmd::Close).unwrap();
        run.await.unwrap();
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    /// A recording that does not fit is not read: the page says so and stays, whatever it sends.
    #[tokio::test]
    async fn a_recording_that_does_not_fit_is_refused() {
        let (file, mut meta) = stepped("large");
        // known from the meta file, and without it found while reading
        for raw in [5 << 20, 0] {
            meta.raw = raw;
            meta.frames = raw / 1000;
            let page = SlowPage::default();
            let (tx, rx) = mpsc::unbounded_channel();
            let out = Box::new(page.clone());
            let mut run = ReplayStream::new(out, meta.clone(), file.clone(), "fp", 0.0, 1.0);
            run.room = Some(5000);
            let (speed, seek) = (1.0, 2000.0);
            tx.send(ReplayCmd::Control { speed, seek }).unwrap();
            tx.send(ReplayCmd::Ping(1.0)).unwrap();
            let run = tokio::spawn(run.run(rx));
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(
                !run.is_finished(),
                "a page that is cut off comes again and again"
            );
            let got = page.take();
            let got: Vec<_> = (got.iter().flat_map(|b| messages(b)))
                .map(Result::unwrap)
                .collect();
            let types: Vec<u8> = got.iter().map(|m| m.ty).collect();
            assert_eq!(types, [s::HELLO, s::STATE, s::PONG]);
            let state: serde_json::Value = serde_json::from_slice(got[1].body).unwrap();
            assert_eq!(state["inGame"], false);
            let message = state["message"].as_str().unwrap();
            assert!(message.contains("does not fit"), "{message}");
            assert_eq!(message.contains("(5 MB)"), raw > 0, "{message}");
            tx.send(ReplayCmd::Close).unwrap();
            run.await.unwrap();
        }
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    /// A page that comes back sends its controls at once, before the recording is read.
    #[tokio::test]
    async fn controls_count_from_the_start_in_any_order() {
        let (file, meta) = stepped("controls");
        let wish = |speed, seek| ReplayCmd::Control { speed, seek };
        for wishes in [
            vec![wish(0.0, 6000.0)],
            vec![wish(0.0, -1.0), wish(f64::NAN, 6000.0)],
            vec![wish(f64::NAN, 6000.0), wish(0.0, -1.0)],
            vec![wish(4.0, 6000.0), wish(0.0, -1.0), ReplayCmd::Ping(1.0)],
        ] {
            let page = SlowPage::default();
            let (tx, rx) = mpsc::unbounded_channel();
            for w in &wishes {
                tx.send(*w).unwrap();
            }
            let out = Box::new(page.clone());
            let run = ReplayStream::new(out, meta.clone(), file.clone(), "fp", 0.0, 1.0).run(rx);
            let run = tokio::spawn(run);
            tokio::time::sleep(Duration::from_millis(400)).await;
            let got = page.take();
            let of = |ty| {
                (got.iter().flat_map(|b| messages(b)).map(Result::unwrap))
                    .filter(move |m| m.ty == ty)
            };
            let told: Vec<(f64, f32)> = of(s::REPLAY)
                .map(|m| {
                    let at = f64::from_le_bytes(m.body[..8].try_into().unwrap());
                    (at, f32::from_le_bytes(m.body[16..20].try_into().unwrap()))
                })
                .collect();
            assert_eq!(told.last(), Some(&(6000.0, 0.0)), "{wishes:?}");
            // and nothing the page asked for already is told otherwise
            assert!(
                told.iter().all(|t| *t == (6000.0, 0.0)),
                "{wishes:?}: {told:?}"
            );
            assert_eq!(le_u32(of(s::POSE).last().unwrap().body, 8), 6000);
            tx.send(ReplayCmd::Close).unwrap();
            run.await.unwrap();
        }
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    /// The page learns from the recording what it is played with, also from one that began before
    /// the join and from one of revision 1.
    #[test]
    fn hello_is_the_recordings() {
        let json = |ty: u8, j: serde_json::Value| {
            let mut w = Writer::default();
            w.json(ty, &j);
            (0, Bytes::from(w.into_vec()))
        };
        use serde_json::json;
        let assets = json!({"id": "26.4.1", "manifest": "elsewhere"});
        let served = json!({"id": "26.4.1", "manifest": "v2/26.4.1.json"});
        let early = json(s::HELLO, json!({"protocol": 2, "viewDistance": 5}));
        let quiet = json(s::STATE, json!({"inGame": false}));
        let joined = json(s::STATE, json!({"game": "26.4", "assets": assets}));
        assert_eq!(
            recorded_hello(&[early, quiet, joined]),
            json!({"protocol": 2, "viewDistance": 5, "game": "26.4", "assets": served})
        );
        let old = json(
            s::HELLO,
            json!({"protocol": 1, "viewDistance": 8, "game": "26.1", "drawnWith": "1.8.9", "worldMinY": -64}),
        );
        let old = recorded_hello(&[old]);
        assert_eq!(
            (&old["protocol"], &old["game"]),
            (&json!(1), &json!("26.1"))
        );
        assert_eq!(old["worldMinY"], -64);
        assert_eq!(old["assets"]["id"], "1.8.9");
        let nothing = recorded_hello(&[]);
        assert_eq!(nothing["protocol"], 1);
        assert!(nothing.get("game").is_none());
    }

    #[test]
    fn the_start_is_in_the_frames() {
        let pose = |t: f64| {
            msg(s::POSE, |w| {
                w.f64(t);
            })
        };
        let hello = msg(s::HELLO, |w| {
            w.u8(0);
        });
        let frames = [(0, hello), (40, pose(5040.0)), (90, pose(5090.0))];
        let frames = frames.map(|(ms, f)| (ms, Bytes::from(f)));
        assert_eq!(recorded_start(&frames), Some(5000.0));
        assert_eq!(recorded_start(&frames[..1]), None);
    }
}
