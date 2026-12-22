//! Playing a recording to one page.
//!
//! The frames carry the bot's clock (POSE, TIME); they are rewritten onto the server's clock so
//! the page's interpolation and clock sync work as live: `t' = anchorWall + (t − start −
//! anchorRec) / speed`. Pausing stops the frames (the page freezes); seeking back resets the
//! page (RESET) and sends the state at the target at once, seeking ahead sends the gap's state
//! — both compacted by [`SeekCompactor`]. Recordings being played are read once and shared by
//! their pages (and kept 30 s after the last one left).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::mpsc;

use crate::feed::now_ms;
use crate::protocol::{PROTOCOL, Writer, s};
use crate::record::{ReplayMeta, read_recording};
use crate::stream::{Out, SOFT_BUFFER};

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

/// The frames of a recording, shared between pages (read again when the file changed: a
/// recording under way).
fn open_recording(file: &Path) -> std::io::Result<Frames> {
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
    let frames = Arc::new(read_recording(file)?);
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

/// The recording's game fields: from its first `HELLO`, or, for a recording started before the
/// bot joined (its `HELLO` names no game), from the first `STATE` that names one.
fn recorded_game(frames: &[(u32, Bytes)]) -> Option<serde_json::Value> {
    let first = |ty: u8, limit: usize| {
        frames.iter().take(limit).find_map(|(_, f)| {
            crate::protocol::messages(f)
                .filter_map(Result::ok)
                .filter(|m| m.ty == ty)
                .filter_map(|m| serde_json::from_slice::<serde_json::Value>(m.body).ok())
                .find(|j| j.get("game").is_some())
        })
    };
    first(s::HELLO, 16).or_else(|| first(s::STATE, usize::MAX))
}

/// When the recording started by the bot's clock in its frames (its meta file may be lost).
fn recorded_start(frames: &[(u32, Bytes)]) -> Option<f64> {
    frames.iter().find_map(|(ms, f)| {
        crate::protocol::messages(f)
            .filter_map(Result::ok)
            .find(|m| m.ty == s::POSE || m.ty == s::TIME)
            .and_then(|m| Some(f64::from_le_bytes(m.body.get(..8)?.try_into().ok()?)))
            .map(|t| t - f64::from(*ms))
    })
}

/// Message types a seek drops (one-off effects that would all play at once).
fn seek_drop(ty: u8) -> bool {
    matches!(
        ty,
        s::HELLO | s::PARTICLES | s::EXPLOSION | s::LIGHTNING | s::EVENTS | s::COLLECT | s::REPLAY
    )
}

const MOVE_BYTES: usize = 40;
const BLOCK_BYTES: usize = 11;

/// The page's lasting state after a run of recorded frames, in few bytes. Kept in order: every
/// message that holds state (inventory, skins …). Compacted: columns (the last CHUNK of each),
/// block changes (the last state per block; a newer column drops the older changes in it),
/// entities spawned and gone again (no SPAWN; their REMOVE only when the page may hold an older
/// one), MOVES (each entity's last), POSE and TIME (the last). Dropped: one-off effects, and the
/// world before a RESET. RESET and STATE are barriers: what else was gathered before them goes
/// out first.
pub struct SeekCompactor {
    out: Vec<Bytes>,
    /// Where in `out` the CHUNK of a column is.
    columns: HashMap<(i32, i32), usize>,
    blocks: HashMap<(i32, i32), HashMap<u32, u16>>,
    block_order: Vec<(i32, i32)>,
    moves: HashMap<u32, Bytes>,
    move_order: Vec<u32>,
    spawned: HashMap<u32, usize>,
    removed: Vec<u32>,
    removed_set: HashSet<u32>,
    extras: HashMap<u32, Vec<usize>>,
    pose: Option<Bytes>,
    time: Option<Bytes>,
    page_empty: bool,
}

fn state_in_game(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body).map_or(true, |v| {
        v.get("inGame")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    })
}

fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn le_i32(b: &[u8], at: usize) -> i32 {
    le_u32(b, at) as i32
}

impl SeekCompactor {
    /// `page_empty`: the page holds nothing yet (a RESET went first).
    #[must_use]
    pub fn new(page_empty: bool) -> Self {
        SeekCompactor {
            out: Vec::new(),
            columns: HashMap::new(),
            blocks: HashMap::new(),
            block_order: Vec::new(),
            moves: HashMap::new(),
            move_order: Vec::new(),
            spawned: HashMap::new(),
            removed: Vec::new(),
            removed_set: HashSet::new(),
            extras: HashMap::new(),
            pose: None,
            time: None,
            page_empty,
        }
    }

    /// Adds a recorded frame.
    pub fn add(&mut self, frame: &Bytes) {
        let mut pos = 0usize;
        while pos + 5 <= frame.len() {
            let ty = frame[pos];
            let len = le_u32(frame, pos + 1) as usize;
            let body = pos + 5;
            let end = body + len;
            if end > frame.len() {
                break;
            }
            let msg = frame.slice(pos..end);
            pos = end;
            if seek_drop(ty) {
                continue;
            }
            if ty == s::RESET || ty == s::STATE {
                if ty == s::RESET {
                    self.drop_world();
                }
                self.flush();
                self.out.push(msg);
                self.page_empty = ty == s::RESET || !state_in_game(&frame[body..end]);
                continue;
            }
            match ty {
                s::BLOCKS => {
                    let mut i = body + 2;
                    while i + BLOCK_BYTES <= end {
                        let (x, y, z) = (le_i32(frame, i), frame[i + 4], le_i32(frame, i + 5));
                        let st = u16::from_le_bytes([frame[i + 9], frame[i + 10]]);
                        let k = (x >> 4, z >> 4);
                        let col = self.blocks.entry(k).or_insert_with(|| {
                            self.block_order.push(k);
                            HashMap::new()
                        });
                        col.insert(
                            ((x & 15) as u32) | (((z & 15) as u32) << 4) | (u32::from(y) << 8),
                            st,
                        );
                        i += BLOCK_BYTES;
                    }
                }
                s::CHUNK | s::UNLOAD if len >= 8 => {
                    let k = (le_i32(frame, body), le_i32(frame, body + 4));
                    self.blocks.remove(&k);
                    if let Some(before) = self.columns.remove(&k) {
                        self.out[before] = Bytes::new();
                    }
                    if ty == s::CHUNK {
                        self.columns.insert(k, self.out.len());
                    }
                    self.out.push(msg);
                }
                s::SPAWN if len >= 4 => {
                    let id = le_u32(frame, body);
                    self.moves.remove(&id);
                    if let Some(&before) = self.spawned.get(&id) {
                        // Spawned again (a new variant): the page keeps its flags and nothing
                        // else, so the new SPAWN goes where the old one was, before them.
                        for j in self.extras.remove(&id).unwrap_or_default() {
                            self.out[j] = Bytes::new();
                        }
                        self.out[before] = msg;
                        continue;
                    }
                    if self.removed_set.remove(&id) {
                        self.removed.retain(|r| *r != id);
                    }
                    self.spawned.insert(id, self.out.len());
                    self.out.push(msg);
                }
                s::REMOVE => {
                    let mut i = body + 2;
                    while i + 4 <= end {
                        let id = le_u32(frame, i);
                        let at = self.spawned.remove(&id);
                        if let Some(at) = at {
                            self.out[at] = Bytes::new();
                            for j in self.extras.remove(&id).unwrap_or_default() {
                                self.out[j] = Bytes::new();
                            }
                        }
                        self.moves.remove(&id);
                        if (at.is_none() || !self.page_empty) && self.removed_set.insert(id) {
                            self.removed.push(id);
                        }
                        i += 4;
                    }
                }
                s::MOVES => {
                    let mut i = body + 2;
                    while i + MOVE_BYTES <= end {
                        let id = le_u32(frame, i);
                        if self
                            .moves
                            .insert(id, frame.slice(i..i + MOVE_BYTES))
                            .is_none()
                        {
                            self.move_order.push(id);
                        }
                        i += MOVE_BYTES;
                    }
                }
                s::EQUIP | s::SKIN | s::LOOKS if len >= 4 => {
                    let id = le_u32(frame, body);
                    if self.spawned.contains_key(&id) {
                        self.extras.entry(id).or_default().push(self.out.len());
                    }
                    self.out.push(msg);
                }
                s::POSE => self.pose = Some(msg),
                s::TIME => self.time = Some(msg),
                _ => self.out.push(msg),
            }
        }
    }

    /// The messages so far (POSE and TIME still on the recording's clock); empties the
    /// compactor.
    pub fn take(&mut self) -> Vec<Bytes> {
        self.flush();
        self.columns.clear();
        std::mem::take(&mut self.out)
            .into_iter()
            .filter(|m| !m.is_empty())
            .collect()
    }

    /// A RESET comes: what was gathered of the world before it is not worth sending. What the
    /// page keeps (inventory, weather, the bot's own looks …) stays.
    fn drop_world(&mut self) {
        // (a message of `flush` starts with one of these and holds only these)
        self.out.retain(|m| {
            !matches!(
                m.first(),
                None | Some(
                    &(s::CHUNK
                        | s::UNLOAD
                        | s::BLOCKS
                        | s::SPAWN
                        | s::MOVES
                        | s::REMOVE
                        | s::EQUIP
                        | s::ESTATE
                        | s::ENTITY
                        | s::CHESTS
                        | s::CRACKS)
                )
            )
        });
        self.columns.clear();
        self.blocks.clear();
        self.moves.clear();
        self.removed.clear();
    }

    fn flush(&mut self) {
        let mut w = Writer::with_capacity(64);
        let list = |w: &mut Writer, ty: u8, items: &[&[u8]]| {
            for part in items.chunks(0xffff) {
                let at = w.begin(ty);
                w.u16(part.len() as u16);
                for b in part {
                    w.bytes(b);
                }
                w.end(at);
            }
        };
        if !self.removed.is_empty() {
            let ids: Vec<[u8; 4]> = self.removed.iter().map(|id| id.to_le_bytes()).collect();
            let refs: Vec<&[u8]> = ids.iter().map(|b| &b[..]).collect();
            list(&mut w, s::REMOVE, &refs);
        }
        if !self.blocks.is_empty() {
            let mut all: Vec<[u8; BLOCK_BYTES]> = Vec::new();
            for k in &self.block_order {
                let Some(col) = self.blocks.get(k) else {
                    continue;
                };
                let mut keys: Vec<_> = col.iter().collect();
                keys.sort_unstable_by_key(|(i, _)| **i);
                for (&i, &st) in keys {
                    let mut b = [0u8; BLOCK_BYTES];
                    b[..4].copy_from_slice(&(k.0 * 16 + (i & 15) as i32).to_le_bytes());
                    b[4] = (i >> 8) as u8;
                    b[5..9].copy_from_slice(&(k.1 * 16 + ((i >> 4) & 15) as i32).to_le_bytes());
                    b[9..].copy_from_slice(&st.to_le_bytes());
                    all.push(b);
                }
            }
            let refs: Vec<&[u8]> = all.iter().map(|b| &b[..]).collect();
            list(&mut w, s::BLOCKS, &refs);
        }
        if !self.moves.is_empty() {
            let refs: Vec<&[u8]> = self
                .move_order
                .iter()
                .filter_map(|id| self.moves.get(id).map(|b| &b[..]))
                .collect();
            list(&mut w, s::MOVES, &refs);
        }
        if !w.is_empty() {
            self.out.push(Bytes::from(w.into_vec()));
        }
        if let Some(t) = self.time.take() {
            self.out.push(t);
        }
        if let Some(p) = self.pose.take() {
            self.out.push(p);
        }
        self.blocks.clear();
        self.block_order.clear();
        self.moves.clear();
        self.move_order.clear();
        self.spawned.clear();
        self.removed.clear();
        self.removed_set.clear();
        self.extras.clear();
    }
}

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
        let file = self.file.clone();
        let frames = match tokio::task::spawn_blocking(move || open_recording(&file)).await {
            Ok(Ok(f)) => f,
            Ok(Err(e)) => {
                log::warn!("[viewer] replay {}: {e}", self.meta.name);
                self.out.terminate();
                return 0;
            }
            Err(_) => return 0,
        };
        self.duration = frames.last().map_or(0.0, |f| f64::from(f.0));
        self.frames = frames;
        // no meta file: the start known so far is the name's, to the minute
        if self.meta.frames == 0
            && let Some(t) = recorded_start(&self.frames)
        {
            self.meta.start = t;
        }
        let mut w = Writer::with_capacity(256);
        let mut hello = serde_json::json!({
            "protocol": PROTOCOL, "version": "1.8.8", "account": self.meta.account, "mode": self.mode,
            "viewDistance": 8, "now": now_ms(),
            "replay": { "name": self.meta.name, "start": self.meta.start, "duration": self.duration },
        });
        // A 26.x recording: its game fields (1.8 recordings have none, so 1.8 replays are as
        // before).
        if let Some(rec) = recorded_game(&self.frames) {
            for k in ["game", "drawnWith", "worldMinY"] {
                if let Some(v) = rec.get(k) {
                    hello[k] = v.clone();
                }
            }
        }
        w.json(s::HELLO, &hello);
        self.send(Bytes::from(w.into_vec()));
        self.anchor(0.0);
        let from = self.from.clamp(0.0, self.duration);
        self.seek(from).await;
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = tick.tick() => self.pump().await,
                c = cmds.recv() => match c {
                    None | Some(ReplayCmd::Close) => break,
                    Some(ReplayCmd::Ping(t)) => {
                        let mut w = Writer::with_capacity(24);
                        let at = w.begin(s::PONG);
                        w.f64(t).f64(now_ms());
                        w.end(at);
                        self.send(Bytes::from(w.into_vec()));
                    }
                    Some(ReplayCmd::Control { speed, seek }) => {
                        let rec = self.rec_now();
                        if speed.is_finite() {
                            self.speed = speed.clamp(0.0, 32.0);
                            self.anchor(rec.min(self.duration));
                        }
                        // the next pump seeks, once the page took what is queued
                        if seek.is_finite() && seek >= 0.0 {
                            self.wanted = Some(seek.min(self.duration));
                        } else {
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
            (c.take(), i)
        })
        .await
        .unwrap_or((Vec::new(), start));
        self.next = next;
        self.anchor(to);
        let mut part: Vec<u8> = Vec::new();
        for m in msgs {
            let m = if m.first().is_some_and(|t| *t == s::POSE || *t == s::TIME) {
                match self.rewrite(&m) {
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
            if let Some(b) = self.rewrite(f) {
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

    /// The frame with its clock fields on the playback clock; `None` when only HELLO is left.
    fn rewrite(&self, frame: &Bytes) -> Option<Bytes> {
        let mut out = frame.to_vec();
        let speed = self.speed.max(1e-3);
        let map = |t: f64| self.anchor_wall + (t - self.meta.start - self.anchor_rec) / speed;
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
        if !force && t - self.status_at < 250.0 {
            return;
        }
        self.status_at = t;
        let mut w = Writer::with_capacity(40);
        let at = w.begin(s::REPLAY);
        w.f64(self.duration.min(self.rec_now()))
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

    /// What the page holds of an entity: its SPAWN, then what came since (a new SPAWN keeps
    /// only the flags).
    #[derive(Debug, Clone, Default, PartialEq)]
    struct Being {
        spawn: Vec<u8>,
        moved: Vec<u8>,
        estate: Vec<u8>,
        since: HashMap<u8, Vec<u8>>,
    }

    /// A column's CHUNK and the blocks changed since.
    type Column = (Vec<u8>, HashMap<Vec<u8>, u16>);

    /// The lasting state of the page (web/src/main.ts).
    #[derive(Debug, Clone, Default, PartialEq)]
    struct World {
        columns: HashMap<(i32, i32), Column>,
        entities: HashMap<u32, Being>,
        texts: HashMap<u32, Vec<u8>>,
        lids: HashMap<Vec<u8>, u8>,
        cracks: Vec<u8>,
        /// The last STATE, INVENTORY, WEATHER.
        last: HashMap<u8, Vec<u8>>,
    }

    impl World {
        fn play(&mut self, frame: &[u8]) {
            for m in messages(frame).map(Result::unwrap) {
                let b = m.body;
                let items = |n: usize| b[2..].chunks_exact(n);
                match m.ty {
                    s::RESET => {
                        let last = std::mem::take(&mut self.last);
                        *self = World {
                            last,
                            ..World::default()
                        };
                    }
                    s::CHUNK => {
                        let k = (le_i32(b, 0), le_i32(b, 4));
                        self.columns.insert(k, (b.to_vec(), HashMap::new()));
                    }
                    s::UNLOAD => {
                        self.columns.remove(&(le_i32(b, 0), le_i32(b, 4)));
                    }
                    s::BLOCKS => {
                        for i in items(BLOCK_BYTES) {
                            let k = (le_i32(i, 0) >> 4, le_i32(i, 5) >> 4);
                            if let Some(c) = self.columns.get_mut(&k) {
                                let state = u16::from_le_bytes([i[9], i[10]]);
                                c.1.insert(i[..9].to_vec(), state);
                            }
                        }
                    }
                    s::SPAWN => {
                        let e = self.entities.entry(le_u32(b, 0)).or_default();
                        let estate = std::mem::take(&mut e.estate);
                        *e = Being {
                            spawn: b.to_vec(),
                            estate,
                            ..Being::default()
                        };
                    }
                    s::MOVES => {
                        for i in items(MOVE_BYTES) {
                            if let Some(e) = self.entities.get_mut(&le_u32(i, 0)) {
                                e.moved = i.to_vec();
                            }
                        }
                    }
                    s::ESTATE => {
                        for i in items(9) {
                            if let Some(e) = self.entities.get_mut(&le_u32(i, 0)) {
                                e.estate = i.to_vec();
                            }
                        }
                    }
                    s::REMOVE => {
                        for i in items(4) {
                            self.entities.remove(&le_u32(i, 0));
                            self.texts.remove(&le_u32(i, 0));
                        }
                    }
                    s::EQUIP | s::SKIN | s::LOOKS => {
                        if let Some(e) = self.entities.get_mut(&le_u32(b, 0)) {
                            e.since.insert(m.ty, b.to_vec());
                        }
                    }
                    s::ENTITY => {
                        let j: serde_json::Value = serde_json::from_slice(b).unwrap();
                        let id = j["id"].as_u64().unwrap() as u32;
                        self.texts.insert(id, b.to_vec());
                    }
                    s::CHESTS => {
                        for i in items(10) {
                            self.lids.insert(i[..9].to_vec(), i[9]);
                        }
                    }
                    s::CRACKS => self.cracks = b.to_vec(),
                    ty => {
                        self.last.insert(ty, b.to_vec());
                    }
                }
            }
        }
    }

    /// Made-up sessions on a few columns and entities, as the feed would record them.
    fn sessions(seed: u64, frames: u16) -> Vec<Bytes> {
        let mut rng = seed;
        let mut roll = move |n: u64| {
            rng = rng
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (rng >> 33) % n
        };
        let mut known = HashSet::new();
        let mut out = Vec::new();
        for i in 0..frames {
            let id = roll(5) as u32;
            let (cx, cz) = (roll(3) as i32 - 1, roll(2) as i32);
            let spawn = |known: &mut HashSet<u32>| {
                let mut f = msg(s::SPAWN, |w| {
                    w.u32(id).u16(i);
                });
                f.extend(msg(s::ENTITY, |w| {
                    w.bytes(format!(r#"{{"id":{id},"n":{i}}}"#).as_bytes());
                }));
                // the first one of an id tells its flags too
                if known.insert(id) {
                    f.extend(msg(s::ESTATE, |w| {
                        w.u16(1).u32(id).u8(0).u32(u32::from(i));
                    }));
                }
                f
            };
            let being = known.contains(&id);
            out.push(match roll(40) {
                0 => {
                    known.clear();
                    msg(s::RESET, |_| {})
                }
                1 => msg(s::STATE, |w| {
                    w.bytes(format!(r#"{{"inGame":true,"n":{i}}}"#).as_bytes());
                }),
                2..=8 => msg(s::CHUNK, |w| {
                    w.i32(cx).i32(cz).u16(i);
                }),
                9 | 10 => msg(s::UNLOAD, |w| {
                    w.i32(cx).i32(cz);
                }),
                11..=17 => msg(s::BLOCKS, |w| {
                    let x = cx * 16 + roll(2) as i32;
                    w.u16(1).i32(x).u8(64).i32(cz * 16).u16(i);
                }),
                18..=21 => spawn(&mut known),
                22 | 23 if being => {
                    known.remove(&id);
                    let mut f = msg(s::REMOVE, |w| {
                        w.u16(1).u32(id);
                    });
                    // the id's next entity, within the tick
                    if roll(2) == 0 {
                        f.extend(spawn(&mut known));
                    }
                    f
                }
                24..=28 if being => msg(s::MOVES, |w| {
                    w.u16(1).u32(id).bytes(&[i as u8; MOVE_BYTES - 4]);
                }),
                29 if being => msg(s::EQUIP, |w| {
                    w.u32(id).u16(i).u16(0);
                }),
                30 if being => msg(s::SKIN, |w| {
                    w.u32(id).u16(i);
                }),
                31 if being => msg(s::LOOKS, |w| {
                    w.u32(id).u16(i);
                }),
                32 if being => msg(s::ESTATE, |w| {
                    w.u16(1).u32(id).u8(1).u32(u32::from(i));
                }),
                33 if being => msg(s::ENTITY, |w| {
                    w.bytes(format!(r#"{{"id":{id},"n":{i}}}"#).as_bytes());
                }),
                34 => msg(s::CHESTS, |w| {
                    w.u16(1).i32(cx).u8(64).i32(cz).u8(i as u8);
                }),
                35 => msg(s::CRACKS, |w| {
                    w.u16(i);
                }),
                36 => msg(s::INVENTORY, |w| {
                    w.u16(i);
                }),
                _ => msg(s::WEATHER, |w| {
                    w.u16(i);
                }),
            });
        }
        out.into_iter().map(Bytes::from).collect()
    }

    /// A seek, back or ahead, leaves the page as playing the frames would, and sends no column
    /// that is not there in the end, nor an older version of one.
    #[test]
    fn a_seek_is_the_full_playback() {
        for seed in 0..400 {
            let frames = sessions(seed, 300);
            for from in [0, 150] {
                let mut played = World::default();
                frames[..from].iter().for_each(|f| played.play(f));
                let mut sought = played.clone();
                let mut c = SeekCompactor::new(from == 0);
                for f in &frames[from..] {
                    played.play(f);
                    c.add(f);
                }
                let sent = c.take().concat();
                sought.play(&sent);
                // (the page looks up the texts of the entities it has, and each SPAWN brings a
                // new one: one left of an entity that is gone never shows)
                for w in [&mut sought, &mut played] {
                    w.texts.retain(|id, _| w.entities.contains_key(id));
                }
                assert_eq!(sought, played, "seed {seed} from {from}");
                let chunks = messages(&sent).map(Result::unwrap);
                let chunks: Vec<_> = chunks.filter(|m| m.ty == s::CHUNK).collect();
                for m in &chunks {
                    let k = (le_i32(m.body, 0), le_i32(m.body, 4));
                    let live = played.columns.get(&k).map(|c| &c.0[..]);
                    assert_eq!(live, Some(m.body), "seed {seed} from {from}: old {k:?}");
                }
                if from == 0 {
                    assert_eq!(chunks.len(), played.columns.len());
                }
            }
        }
    }

    #[test]
    fn compactor_keeps_the_last_state() {
        let mut c = SeekCompactor::new(true);
        let mut f = Vec::new();
        f.extend(msg(s::SPAWN, |w| {
            w.u32(5);
        }));
        f.extend(msg(s::SPAWN, |w| {
            w.u32(6);
        }));
        f.extend(msg(s::BLOCKS, |w| {
            w.u16(2)
                .i32(1)
                .u8(64)
                .i32(2)
                .u16(16)
                .i32(1)
                .u8(64)
                .i32(2)
                .u16(32);
        }));
        f.extend(msg(s::MOVES, |w| {
            w.u16(1)
                .u32(6)
                .f64(1.0)
                .f64(2.0)
                .f64(3.0)
                .f32(0.0)
                .f32(0.0)
                .f32(0.0);
        }));
        f.extend(msg(s::PARTICLES, |w| {
            w.u16(0);
        }));
        f.extend(msg(s::REMOVE, |w| {
            w.u16(1).u32(5);
        }));
        f.extend(msg(s::POSE, |w| {
            w.f64(1.0);
        }));
        f.extend(msg(s::POSE, |w| {
            w.f64(2.0);
        }));
        c.add(&Bytes::from(f));
        let out: Vec<u8> = c.take().concat();
        let types: Vec<u8> = messages(&out).map(|m| m.unwrap().ty).collect();
        // entity 5 came and went: nothing of it; one BLOCKS with the last state; one POSE
        assert_eq!(types, vec![s::SPAWN, s::BLOCKS, s::MOVES, s::POSE]);
        let m: Vec<_> = messages(&out).map(Result::unwrap).collect();
        assert_eq!(le_u32(m[0].body, 0), 6);
        assert_eq!(m[1].body[..2], [1, 0]);
        assert_eq!(u16::from_le_bytes([m[1].body[11], m[1].body[12]]), 32);
        assert_eq!(f64::from_le_bytes(m[3].body[..8].try_into().unwrap()), 2.0);
    }
}
