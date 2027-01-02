//! Recordings: what a page would have received, written to disk while the bot plays, and
//! played back later on the same page ([`crate::replay`]).
//!
//! A [`FeedRecorder`] is a stream of the viewer's hub that never backs up and needs no ACKs, so
//! the file holds exactly the live stream (HELLO, snapshot, columns nearest first, every tick
//! frame including the volatile part).
//!
//! ```text
//! file  <dir>/<name>.rec    gzip of records: u32 ms since the start, u32 length, the frame (LE)
//! meta  <dir>/<name>.json   {name, account, start, end?, bytes, raw, frames, note?}
//! ```
//!
//! A thread per recording on disk writes the file, so that the bot's ticks never wait for the disk.
//! It flushes the gzip stream every 10 s, so a recording under way (or cut off by a crash) plays
//! too; `end` is written when it stops. Names are the UTC start time: `YYYY-MM-DD_HH-MM[-n]`.

use std::fs::File;
use std::io::{BufWriter, ErrorKind, Read as _, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::Viewer;
use crate::feed::{now_ms, wall_ms};
use crate::hub::StreamId;
use crate::protocol::s;
use crate::stream::Out;

const FLUSH_EVERY: Duration = Duration::from_secs(10);
/// How often the writer takes the frames that wait, and how many bytes of them wake it before.
const LOOK_EVERY: Duration = Duration::from_secs(1);
const WAKE_AT: usize = 256 << 10;
/// What may wait for the disk (bytes); behind further, the recording ends.
const MAX_QUEUE: usize = if cfg!(test) { 1 << 20 } else { 32 << 20 };
/// What a frame that waits takes besides its bytes.
const QUEUED: usize = 96;
/// A recording without an end not written for this long was cut off (by a crash).
const UNDER_WAY: Duration = Duration::from_secs(600);
/// A runaway recording stops here (raw bytes).
const MAX_RAW: u64 = 400 << 20;
/// One that is only in memory ends when it takes more than this (bytes of memory).
const MAX_HELD: usize = 64 << 20;
/// Frames in memory are compressed once they take so much.
const PACK_AT: usize = 4 << 20;
/// What is compressed in memory lies in pieces of this size: nothing large is ever moved.
const PIECE: usize = 256 << 10;
/// The wire revision recordings are made in. (Those of releases to 0.9.2 are in 1, and still play.)
const REVISION: u32 = 2;

/// A recording's meta file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ReplayMeta {
    pub name: String,
    pub account: String,
    /// Start, ms since the Unix epoch.
    pub start: f64,
    /// The same moment on the clock of the frames ([`crate::now_ms`]), which goes on evenly when the
    /// computer's is set. (Recordings before 0.9.8 do not have it: there it is `start`.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<f64>,
    /// End (missing while recording or after a crash).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    /// Compressed bytes (while it is only in memory: of the part that is compressed already).
    pub bytes: u64,
    /// Uncompressed record bytes.
    pub raw: u64,
    pub frames: u64,
    /// Why it was kept (e.g. a dash cam trigger).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl ReplayMeta {
    /// Writes the meta file, whole or not at all (a crash leaves the last one).
    fn store(&self, dir: &Path) {
        if let Ok(j) = serde_json::to_vec(self) {
            let tmp = dir.join(format!("{}.json.tmp", self.name));
            let stored = std::fs::write(&tmp, j)
                .and_then(|()| std::fs::rename(&tmp, dir.join(format!("{}.json", self.name))));
            if stored.is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }

    /// The meta of recording `name`: its meta file, or when that is missing or torn (a crash)
    /// what the `.rec` file and its name tell.
    fn load(dir: &Path, name: &str) -> Option<Self> {
        let rec = std::fs::metadata(dir.join(format!("{name}.rec"))).ok()?;
        let meta = std::fs::read(dir.join(format!("{name}.json")))
            .ok()
            .and_then(|j| serde_json::from_slice::<Self>(&j).ok())
            .filter(|m| m.name == name);
        Some(meta.unwrap_or_else(|| ReplayMeta {
            name: name.to_string(),
            account: String::new(),
            start: stamp_ms(name),
            clock: None,
            end: None,
            bytes: rec.len(),
            raw: 0,
            frames: 0,
            note: None,
        }))
    }
}

/// Whether `name` is a recording name (`YYYY-MM-DD_HH-MM` with an optional `-n`).
#[must_use]
pub fn valid_recording_name(name: &str) -> bool {
    let b = name.as_bytes();
    if b.len() < 16 {
        return false;
    }
    let pat = b"dddd-dd-dd_dd-dd";
    for (c, p) in b.iter().zip(pat) {
        let ok = if *p == b'd' {
            c.is_ascii_digit()
        } else {
            c == p
        };
        if !ok {
            return false;
        }
    }
    match &b[16..] {
        [] => true,
        [b'-', rest @ ..] => {
            !rest.is_empty() && rest.len() <= 6 && rest.iter().all(u8::is_ascii_digit)
        }
        _ => false,
    }
}

/// `YYYY-MM-DD_HH-MM` (UTC) of a time in ms since the epoch.
#[must_use]
pub fn stamp(ms: f64) -> String {
    let secs = (ms / 1000.0).floor() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}_{:02}-{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// The time a valid recording name stands for ([`stamp`] back to ms since the epoch).
fn stamp_ms(name: &str) -> f64 {
    let n = |r: std::ops::Range<usize>| name[r].parse::<i64>().unwrap_or(0);
    let (y, m, d) = (n(0..4), n(5..7), n(8..10));
    // days since 1970-01-01 of a civil date, the inverse of `stamp`'s
    let y = y - i64::from(m <= 2);
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let yoe = y.rem_euclid(400);
    let days = y.div_euclid(400) * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    ((days * 24 + n(11..13)) * 60 + n(14..16)) as f64 * 60_000.0
}

/// A free recording name in `dir` for a start at `ms`.
#[must_use]
pub fn recording_name(ms: f64, dir: &Path) -> String {
    let base = stamp(ms);
    let mut name = base.clone();
    let mut i = 2;
    while dir.join(format!("{name}.rec")).exists() {
        name = format!("{base}-{i}");
        i += 1;
    }
    name
}

/// The new file of a recording that started at `start`, and its name.
fn create(dir: &Path, start: f64) -> std::io::Result<(String, Disk)> {
    std::fs::create_dir_all(dir)?;
    // Another bot may take the free name first: then the next one.
    let mut tries = 0;
    loop {
        let name = recording_name(start, dir);
        match Disk::create(dir, &name) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists && tries < 100 => tries += 1,
            r => return r.map(|f| (name, f)),
        }
    }
}

/// Removes the recording `name`.
fn remove_files(dir: &Path, name: &str) {
    for ext in ["rec", "json", "json.tmp"] {
        let _ = std::fs::remove_file(dir.join(format!("{name}.{ext}")));
    }
}

/// The file of a recording.
struct Disk {
    file: File,
    #[cfg(test)]
    faults: Arc<tests::Faults>,
}

impl Disk {
    /// The new file `<dir>/<name>.rec`.
    fn create(dir: &Path, name: &str) -> std::io::Result<Self> {
        Ok(Disk {
            file: File::create_new(dir.join(format!("{name}.rec")))?,
            #[cfg(test)]
            faults: tests::Faults::of(dir),
        })
    }

    fn sync(&self) -> std::io::Result<()> {
        #[cfg(test)]
        self.faults.pass()?;
        self.file.sync_data()
    }
}

impl Write for Disk {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        #[cfg(test)]
        self.faults.pass()?;
        self.file.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// Where the gzip output goes: memory until there is a file.
#[derive(Default)]
struct Spill {
    /// Each of [`PIECE`].
    held: Vec<Vec<u8>>,
    file: Option<BufWriter<Disk>>,
    /// The file has a hole or an end here: nothing may follow (the encoder writes when dropped).
    failed: bool,
    bytes: u64,
}

impl Spill {
    fn keep(&mut self, mut buf: &[u8]) {
        while !buf.is_empty() {
            if self.held.last().is_none_or(|p| p.len() == PIECE) {
                self.held.push(Vec::with_capacity(PIECE));
            }
            if let Some(piece) = self.held.last_mut() {
                let (now, later) = buf.split_at(buf.len().min(PIECE - piece.len()));
                piece.extend_from_slice(now);
                buf = later;
            }
        }
    }

    /// From here on to a file, what is in memory first.
    fn move_to_file(&mut self, disk: Disk) -> std::io::Result<()> {
        self.file = Some(BufWriter::new(disk));
        for piece in std::mem::take(&mut self.held) {
            self.on_file(|f| f.write_all(&piece))?;
        }
        Ok(())
    }

    fn on_file(
        &mut self,
        f: impl FnOnce(&mut BufWriter<Disk>) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        if self.failed {
            return Err(ErrorKind::Other.into());
        }
        let done = self.file.as_mut().map_or(Ok(()), f);
        self.failed = done.is_err();
        done
    }
}

impl Write for Spill {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.file.is_some() {
            self.on_file(|f| f.write_all(buf))?;
        } else {
            self.keep(buf);
        }
        self.bytes += buf.len() as u64;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.on_file(BufWriter::flush)
    }
}

/// Appends a record.
fn write_record(gz: &mut GzEncoder<Spill>, ms: u32, frame: &[u8]) -> std::io::Result<()> {
    let mut head = [0u8; 8];
    head[..4].copy_from_slice(&ms.to_le_bytes());
    head[4..].copy_from_slice(&(frame.len() as u32).to_le_bytes());
    gz.write_all(&head)?;
    gz.write_all(frame)
}

/// A frame on its way to the disk, or in memory in case it is to go there.
struct Queued {
    ms: u32,
    /// The recording's `start` and `clock`, as known with this frame.
    start: (f64, Option<f64>),
    frame: Bytes,
}

impl Queued {
    /// The memory it takes at most: a buffer grows by doubling, and the smallest have 256 bytes.
    fn memory(&self) -> usize {
        2 * self.frame.len().max(256) + QUEUED
    }
}

/// Compresses what waits in the memory of a recording, on a thread of its own: the bot's tick waits
/// for none of it. The thread is there only for that, and only one at a time (`packing`).
fn pack(state: &Mutex<RecState>) {
    /// However the thread ends, nobody waits for it after that.
    struct Done<'a>(&'a Mutex<RecState>);
    impl Drop for Done<'_> {
        fn drop(&mut self) {
            let mut g = lock(self.0);
            if g.packing {
                // (a panic: the encoder is gone, and the start of the recording with it)
                g.packing = false;
                g.close();
            }
            g.bell.notify_all();
        }
    }
    let _done = Done(state);
    let (mut gz, frames) = {
        let mut g = lock(state);
        (
            g.gz.take().unwrap_or_else(encoder),
            std::mem::take(&mut g.waiting),
        )
    };
    let mut raw = 0;
    for q in frames {
        raw += q.memory();
        // (memory takes everything)
        let _ = write_record(&mut gz, q.ms, &q.frame);
    }
    let mut g = lock(state);
    if matches!(g.to, Target::Memory) {
        g.raw -= raw;
        g.packed = gz.get_ref().held.len() * PIECE;
        g.meta.bytes = gz.get_ref().bytes;
        g.gz = Some(gz);
    }
    g.packing = false;
}

fn encoder() -> GzEncoder<Spill> {
    GzEncoder::new(Spill::default(), Compression::new(6))
}

/// Where a recording's frames go.
enum Target {
    /// To `waiting`, as they are: all columns in view come at once, while the bot's tick waits. Once
    /// they are [`PACK_AT`], [`pack`] moves them to `gz`.
    Memory,
    /// To the [`DiskWriter`], over `waiting`.
    Disk,
    /// (the [`DiskWriter`] writes what still waits and finishes the file)
    Ended,
}

/// What the bot's thread touches of a recording: its lock is never held over disk work.
struct RecState {
    to: Target,
    meta: ReplayMeta,
    t0: Instant,
    /// The bot was in a world in some frame: time runs from that frame on. Frames before it (a
    /// recording started before the join) are stamped 0, so 0:00 is the first in-game moment.
    started: bool,
    /// What the [`DiskWriter`] takes next. It looks once in a while: waking it for every frame
    /// would cost the bot's thread more than the frame. In memory: what comes after `gz`.
    waiting: Vec<Queued>,
    /// In memory: the recording up to `waiting`, as it will be in the file ([`pack`] has it while it
    /// works).
    gz: Option<GzEncoder<Spill>>,
    packing: bool,
    /// The memory taken by frames that are not compressed yet, and by those that are.
    raw: usize,
    packed: usize,
    /// Bytes on their way to the disk, those the writer has in hand included; not what was in
    /// memory before.
    queued: Arc<AtomicUsize>,
    /// Wakes the writer early: a lot waits, or the recording ended. Also whoever waits for [`pack`].
    bell: Arc<Condvar>,
}

/// Whether a frame shows the bot in a world (a POSE, or a STATE with `inGame`).
fn shows_in_game(frame: &[u8]) -> bool {
    crate::protocol::messages(frame)
        .map_while(Result::ok)
        .any(|m| match m.ty {
            s::POSE => true,
            s::STATE => serde_json::from_slice::<serde_json::Value>(m.body)
                .is_ok_and(|v| v["inGame"].as_bool() == Some(true)),
            _ => false,
        })
}

impl RecState {
    fn write(&mut self, frame: Bytes) -> bool {
        if self.closed() || frame.is_empty() {
            return !self.closed();
        }
        if !self.started && shows_in_game(&frame) {
            self.started = true;
            self.t0 = Instant::now();
            (self.meta.start, self.meta.clock) = (wall_ms(), Some(now_ms()));
        }
        let ms = if self.started {
            self.t0.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
        } else {
            0
        };
        let n = frame.len();
        let start = (self.meta.start, self.meta.clock);
        let taken = match self.to {
            Target::Memory => {
                let q = Queued { ms, start, frame };
                self.raw += q.memory();
                self.waiting.push(q);
                let fits = self.raw + self.packed <= MAX_HELD;
                if !fits {
                    log::warn!(
                        "[record] a recording in memory takes more than {} MB, stopping",
                        MAX_HELD >> 20
                    );
                }
                fits
            }
            Target::Disk => {
                let queued = self.queued.fetch_add(n + QUEUED, Ordering::Relaxed);
                let after = queued + n + QUEUED;
                if queued > 0 && after > MAX_QUEUE {
                    // (without some of its frames a recording is worth nothing)
                    log::warn!(
                        "[record] {}: the disk does not keep up ({} MB wait for it), stopping",
                        self.meta.name,
                        queued >> 20
                    );
                    false
                } else {
                    self.waiting.push(Queued { ms, start, frame });
                    if queued < WAKE_AT && after >= WAKE_AT {
                        self.bell.notify_one();
                    }
                    true
                }
            }
            Target::Ended => false,
        };
        if !taken {
            self.close();
            return false;
        }
        self.meta.raw += n as u64 + 8;
        self.meta.frames += 1;
        if self.meta.raw > MAX_RAW {
            log::warn!("[record] {}: too big, stopping", self.meta.name);
            self.close();
            return false;
        }
        true
    }

    fn closed(&self) -> bool {
        matches!(self.to, Target::Ended)
    }

    /// No more frames. What is on its way to the disk still gets there.
    fn close(&mut self) {
        if self.closed() {
            return;
        }
        if matches!(self.to, Target::Memory) {
            // (nobody will ask for them)
            self.waiting = Vec::new();
            self.gz = None;
            (self.raw, self.packed) = (0, 0);
        }
        self.to = Target::Ended;
        self.bell.notify_one();
        // (not the clock's time: it may have been set since the start)
        let ms = (self.t0.elapsed().as_secs_f64() * 1000.0).round();
        self.meta.end = Some(self.meta.start + ms);
    }
}

/// The thread of a recording on disk: compresses, writes, flushes and in the end syncs.
struct DiskWriter {
    gz: GzEncoder<Spill>,
    /// What was in memory and is not in `gz` yet: it goes first.
    held: Vec<Queued>,
    queued: Arc<AtomicUsize>,
    bell: Arc<Condvar>,
    /// Of what is written.
    meta: ReplayMeta,
    dir: PathBuf,
    state: Arc<Mutex<RecState>>,
}

impl DiskWriter {
    /// Writes the recording until its end; `begun` is told whether what was in memory is on disk.
    /// (When it is not, there is no file.)
    fn run(mut self, disk: Disk, begun: &mpsc::Sender<bool>) {
        if let Err(e) = self.begin(disk) {
            log::warn!("[record] {}: {e}, not kept", self.meta.name);
            {
                let mut g = lock(&self.state);
                g.close();
                g.waiting = Vec::new();
            }
            drop(self.gz);
            remove_files(&self.dir, &self.meta.name);
            let _ = begun.send(false);
            return;
        }
        {
            let mut g = lock(&self.state);
            g.meta.name.clone_from(&self.meta.name);
            g.meta.note.clone_from(&self.meta.note);
        }
        let _ = begun.send(true);
        let written = self.write_queue();
        if let Err(e) = &written {
            log::warn!("[record] {}: {e}, stopping", self.meta.name);
            lock(&self.state).close();
        }
        self.end(written.is_ok());
    }

    fn begin(&mut self, disk: Disk) -> std::io::Result<()> {
        // (a process that is killed meanwhile leaves the start, the account and the note)
        self.meta.store(&self.dir);
        self.gz.get_mut().move_to_file(disk)?;
        // (the meta has counted them)
        for q in std::mem::take(&mut self.held) {
            write_record(&mut self.gz, q.ms, &q.frame)?;
        }
        self.flush()
    }

    /// From here on the file plays up to here, whatever happens to the process.
    fn flush(&mut self) -> std::io::Result<()> {
        self.gz.flush()?;
        self.meta.bytes = self.gz.get_ref().bytes;
        self.meta.store(&self.dir);
        lock(&self.state).meta.bytes = self.meta.bytes;
        Ok(())
    }

    fn write_queue(&mut self) -> std::io::Result<()> {
        // (the first flush is due at once: with it the file has the world it starts in)
        let mut flush_at = Instant::now();
        let mut unflushed = false;
        loop {
            let (frames, ended) = self.next();
            unflushed |= !frames.is_empty();
            for q in frames {
                write_record(&mut self.gz, q.ms, &q.frame)?;
                let cost = q.frame.len() + QUEUED;
                self.queued.fetch_sub(cost, Ordering::Relaxed);
                (self.meta.start, self.meta.clock) = q.start;
                self.meta.raw += q.frame.len() as u64 + 8;
                self.meta.frames += 1;
            }
            if ended {
                return Ok(());
            }
            if unflushed && Instant::now() >= flush_at {
                self.flush()?;
                unflushed = false;
                flush_at = Instant::now() + FLUSH_EVERY;
            }
        }
    }

    /// The frames that came within [`LOOK_EVERY`], or fewer when there is reason to hurry; and
    /// whether they are the last ones.
    fn next(&self) -> (Vec<Queued>, bool) {
        let idle = |g: &mut RecState| !g.closed() && g.queued.load(Ordering::Relaxed) < WAKE_AT;
        let (mut g, _) = self
            .bell
            .wait_timeout_while(lock(&self.state), LOOK_EVERY, idle)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (std::mem::take(&mut g.waiting), g.closed())
    }

    fn end(mut self, whole: bool) {
        if whole {
            let done = self.gz.try_finish().and_then(|()| {
                self.gz.get_mut().on_file(|f| {
                    f.flush()?;
                    f.get_ref().sync()
                })
            });
            if let Err(e) = done {
                log::warn!("[record] {}: {e}, its end is missing", self.meta.name);
            }
        }
        self.meta.bytes = self.gz.get_ref().bytes;
        self.meta.end = lock(&self.state).meta.end;
        self.meta.store(&self.dir);
        let mut g = lock(&self.state);
        g.waiting = Vec::new();
        g.meta = self.meta;
    }
}

struct RecOut(Arc<Mutex<RecState>>);

pub(crate) fn lock<T>(s: &Mutex<T>) -> MutexGuard<'_, T> {
    s.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Out for RecOut {
    fn send(&mut self, frame: Bytes) -> bool {
        let mut g = lock(&self.0);
        let open = g.write(frame);
        let waits: usize = if g.packing { 0 } else { g.raw };
        if waits >= PACK_AT && matches!(g.to, Target::Memory) {
            g.packing = true;
            drop(g);
            let state = Arc::clone(&self.0);
            let thread = std::thread::Builder::new()
                .name("viewer-pack".into())
                .spawn(move || pack(&state));
            if thread.is_err() {
                // (the next frame tries again, until it is too much)
                let mut g = lock(&self.0);
                g.packing = false;
                g.bell.notify_all();
            }
        }
        open
    }
    fn buffered(&self) -> usize {
        0
    }
    fn is_open(&self) -> bool {
        !lock(&self.0).closed()
    }
    fn terminate(&mut self) {
        lock(&self.0).close();
    }
}

/// A recording of a viewer's stream. Dropping it stops it (the file is finished).
///
/// The bot's thread only hands its frames over; a thread of the recording, there while it is on
/// disk, compresses and writes them. When the disk falls too far behind, or is full, the recording
/// ends by itself with a warning in the log and plays up to there. In memory the newest frames stay as
/// they are and a thread compresses them every few MB; one that takes more than 64 MB ends, too.
pub struct FeedRecorder {
    state: Arc<Mutex<RecState>>,
    dir: PathBuf,
    /// The [`DiskWriter`]'s thread.
    writer: Mutex<Option<JoinHandle<()>>>,
    viewer: Viewer,
    id: Option<StreamId>,
}

impl std::fmt::Debug for FeedRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FeedRecorder")
            .field("meta", &self.meta())
            .finish()
    }
}

impl FeedRecorder {
    /// Starts recording `viewer`'s stream into `dir` (on disk at once).
    #[must_use]
    pub fn start(viewer: &Viewer, dir: impl Into<PathBuf>) -> Self {
        Self::start_revision(viewer, dir, REVISION)
    }

    /// Internal: [`FeedRecorder::start`] in a wire revision. Not public API, open only for this
    /// workspace's tests.
    #[doc(hidden)]
    #[must_use]
    pub fn start_revision(viewer: &Viewer, dir: impl Into<PathBuf>, revision: u32) -> Self {
        // (the file first: then its thread compresses the first frames, too)
        let mut r = Self::new(viewer, dir.into());
        r.spill(None);
        r.attach(revision);
        r
    }

    /// Starts recording in memory: no file until [`FeedRecorder::spill`] (the dash cam's segments).
    #[must_use]
    pub fn in_memory(viewer: &Viewer, dir: impl Into<PathBuf>) -> Self {
        let mut r = Self::new(viewer, dir.into());
        r.attach(REVISION);
        r
    }

    fn new(viewer: &Viewer, dir: PathBuf) -> Self {
        let state = Arc::new(Mutex::new(RecState {
            to: Target::Memory,
            meta: ReplayMeta {
                name: String::new(),
                account: viewer.config().account.clone(),
                start: wall_ms(),
                clock: None,
                end: None,
                bytes: 0,
                raw: 0,
                frames: 0,
                note: None,
            },
            t0: Instant::now(),
            started: false,
            waiting: Vec::new(),
            gz: None,
            packing: false,
            raw: 0,
            packed: 0,
            queued: Arc::default(),
            bell: Arc::default(),
        }));
        FeedRecorder {
            state,
            dir,
            writer: Mutex::new(None),
            viewer: viewer.clone(),
            id: None,
        }
    }

    /// The frames come from here on.
    fn attach(&mut self, revision: u32) {
        let out = Box::new(RecOut(Arc::clone(&self.state)));
        let hub = self.viewer.hub();
        self.id = Some(hub.add_revision(revision, out, "tp", u64::MAX, false));
    }

    /// Puts the recording on disk (from its start) and keeps writing there; `note` is shown in
    /// the list. Returns its name once what was in memory is written, or '' when that failed: then
    /// the recording has ended and there is no file.
    pub fn spill(&self, note: Option<&str>) -> String {
        // (held to the end: another caller gets the name then)
        let mut writer = lock(&self.writer);
        let start = {
            let g = lock(&self.state);
            match g.to {
                Target::Memory => g.meta.start,
                Target::Disk => return g.meta.name.clone(),
                Target::Ended => return String::new(),
            }
        };
        let (name, disk) = match create(&self.dir, start) {
            Ok(x) => x,
            Err(e) => {
                log::warn!("[record] {}: {e}", self.dir.display());
                lock(&self.state).close();
                return String::new();
            }
        };
        let (begun_tx, begun) = mpsc::channel();
        let begins = {
            let g = lock(&self.state);
            let bell = Arc::clone(&g.bell);
            // (what is being compressed goes before what waits)
            let mut g = (bell.wait_while(g, |g| g.packing))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            // (not when it got too big just now)
            matches!(g.to, Target::Memory).then(|| {
                g.to = Target::Disk;
                let gz = g.gz.take().unwrap_or_else(encoder);
                let held = std::mem::take(&mut g.waiting);
                (g.raw, g.packed) = (0, 0);
                (gz, held, g.meta.clone(), Arc::clone(&g.queued), bell)
            })
        };
        let thread = begins.and_then(|(gz, held, mut meta, queued, bell)| {
            meta.name.clone_from(&name);
            meta.note = note.map(str::to_string);
            let w = DiskWriter {
                gz,
                held,
                queued,
                bell,
                meta,
                dir: self.dir.clone(),
                state: Arc::clone(&self.state),
            };
            std::thread::Builder::new()
                .name("viewer-record".into())
                .spawn(move || w.run(disk, &begun_tx))
                .inspect_err(|e| log::warn!("[record] no thread: {e}"))
                .ok()
        });
        let Some(thread) = thread else {
            lock(&self.state).close();
            remove_files(&self.dir, &name);
            return String::new();
        };
        if begun.recv() != Ok(true) {
            let _ = thread.join();
            return String::new();
        }
        *writer = Some(thread);
        name
    }

    /// Still recording.
    #[must_use]
    pub fn running(&self) -> bool {
        !lock(&self.state).closed()
    }

    /// Ends it as a full or failed one ends itself.
    #[cfg(test)]
    pub(crate) fn end(&self) {
        lock(&self.state).close();
    }

    /// Only in memory so far.
    #[must_use]
    pub fn in_memory_only(&self) -> bool {
        !matches!(lock(&self.state).to, Target::Disk)
    }

    /// The meta as it is now.
    #[must_use]
    pub fn meta(&self) -> ReplayMeta {
        lock(&self.state).meta.clone()
    }

    /// Ends the recording (a recording only in memory is dropped) and returns its meta, once the
    /// file is complete and synced: it waits for the disk.
    pub fn stop(&mut self) -> ReplayMeta {
        if let Some(id) = self.id.take() {
            self.viewer.hub().remove(id, false);
        }
        lock(&self.state).close();
        if let Some(thread) = lock(&self.writer).take() {
            let _ = thread.join();
        }
        lock(&self.state).meta.clone()
    }
}

impl Drop for FeedRecorder {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The recordings in `dir`, newest first.
#[must_use]
pub fn list_recordings(dir: &Path) -> Vec<ReplayMeta> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<ReplayMeta> = rd
        .flatten()
        .filter_map(|e| {
            let file = e.file_name();
            let name = file.to_str()?.strip_suffix(".rec")?;
            valid_recording_name(name)
                .then(|| ReplayMeta::load(dir, name))
                .flatten()
        })
        .collect();
    out.sort_by(|a, b| b.start.total_cmp(&a.start));
    out
}

/// Removes the oldest recordings until the folder holds at most `max_bytes` and none is older
/// than `max_age`; `keep` is never removed, nor is a recording under way (without an end and
/// written within the last 10 minutes), such as another bot's in the same folder. Returns the
/// removed names.
pub fn prune_recordings(
    dir: &Path,
    max_bytes: u64,
    max_age: Duration,
    keep: Option<&str>,
) -> Vec<String> {
    let mut list = list_recordings(dir);
    list.reverse(); // oldest first
    let mut total: u64 = list.iter().map(|m| m.bytes).sum();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64;
    let cut = now - max_age.as_millis() as f64;
    let under_way = |m: &ReplayMeta| {
        m.end.is_none()
            && std::fs::metadata(dir.join(format!("{}.rec", m.name)))
                .and_then(|f| f.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|d| d < UNDER_WAY))
    };
    let mut gone = Vec::new();
    for m in list {
        if Some(m.name.as_str()) == keep {
            continue;
        }
        if total <= max_bytes && m.start >= cut || under_way(&m) {
            continue;
        }
        remove_files(dir, &m.name);
        total = total.saturating_sub(m.bytes);
        gone.push(m.name);
    }
    gone
}

/// The frames of a recording `(ms since start, frame)`; a cut-off tail (a recording under way)
/// is dropped.
pub fn read_recording(file: &Path) -> std::io::Result<Vec<(u32, Bytes)>> {
    read_frames(file, u64::MAX)
}

/// What a frame takes in memory besides its bytes.
pub(crate) const FRAME_IN_MEMORY: u64 = 64;

/// [`read_recording`], or `FileTooLarge` when the frames take more than `room` bytes of memory.
pub(crate) fn read_frames(file: &Path, room: u64) -> std::io::Result<Vec<(u32, Bytes)>> {
    let f = File::open(file)?;
    let mut raw = 0;
    let mut gz = flate2::read::GzDecoder::new(std::io::BufReader::with_capacity(256 * 1024, f));
    let mut frames = Vec::new();
    let mut buf: Vec<u8> = Vec::with_capacity(1 << 20);
    let mut chunk = vec![0u8; 256 * 1024];
    let parse = |buf: &mut Vec<u8>, frames: &mut Vec<(u32, Bytes)>| {
        let mut pos = 0;
        while pos + 8 <= buf.len() {
            let t = u32::from_le_bytes(buf[pos..pos + 4].try_into().unwrap_or_default());
            let len =
                u32::from_le_bytes(buf[pos + 4..pos + 8].try_into().unwrap_or_default()) as usize;
            if pos + 8 + len > buf.len() {
                break;
            }
            frames.push((t, Bytes::copy_from_slice(&buf[pos + 8..pos + 8 + len])));
            pos += 8 + len;
        }
        buf.drain(..pos);
    };
    loop {
        match gz.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                raw += n as u64;
                if raw + frames.len() as u64 * FRAME_IN_MEMORY > room {
                    return Err(ErrorKind::FileTooLarge.into());
                }
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() >= 1 << 20 {
                    parse(&mut buf, &mut frames);
                }
            }
            // a recording under way ends without the gzip trailer
            Err(_) => break,
        }
    }
    parse(&mut buf, &mut frames);
    Ok(frames)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashSet;
    use std::sync::PoisonError;
    use std::sync::atomic::AtomicBool;

    use super::*;

    /// What a test makes the disk under a folder do.
    #[derive(Default)]
    pub(crate) struct Faults {
        /// While a test holds it, writes and syncs do not return.
        stuck: Mutex<()>,
        full: AtomicBool,
    }

    static FAULTS: Mutex<Vec<(PathBuf, Arc<Faults>)>> = Mutex::new(Vec::new());

    impl Faults {
        pub(crate) fn of(dir: &Path) -> Arc<Faults> {
            let mut all = FAULTS.lock().unwrap();
            if let Some((_, f)) = all.iter().find(|(d, _)| d == dir) {
                return Arc::clone(f);
            }
            let f = Arc::<Faults>::default();
            all.push((dir.to_path_buf(), Arc::clone(&f)));
            f
        }

        pub(crate) fn stick(&self) -> MutexGuard<'_, ()> {
            self.stuck.lock().unwrap_or_else(PoisonError::into_inner)
        }

        pub(crate) fn fill(&self, full: bool) {
            self.full.store(full, Ordering::Relaxed);
        }

        pub(super) fn pass(&self) -> std::io::Result<()> {
            drop(self.stick());
            if self.full.load(Ordering::Relaxed) {
                return Err(ErrorKind::StorageFull.into());
            }
            Ok(())
        }
    }

    /// Whether `f` returns soon, also with the disk stuck.
    pub(crate) fn returns<'s, T: Send + 's>(
        s: &'s std::thread::Scope<'s, '_>,
        f: impl FnOnce() -> T + Send + 's,
    ) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        s.spawn(move || tx.send(f()));
        rx.recv_timeout(Duration::from_secs(5)).is_ok()
    }

    /// Frame number `i` for the recordings of `v`: a status that gzip cannot make small.
    pub(crate) fn frame(v: &Viewer, i: u32) {
        let mut x = u64::from(i) + 1;
        let noise: String = (0..125)
            .map(|_| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                format!("{:08x}", x >> 32)
            })
            .collect();
        v.hub().set_status(&format!("{i} {noise}"), "");
    }

    /// The numbers of the frames in a recording.
    pub(crate) fn numbers(dir: &Path, name: &str) -> Vec<u32> {
        let frames = read_recording(&dir.join(format!("{name}.rec"))).unwrap();
        (frames.iter())
            .flat_map(|(_, f)| crate::protocol::messages(f).map(Result::unwrap))
            .filter(|m| m.ty == s::STATE)
            .filter_map(|m| {
                let j: serde_json::Value = serde_json::from_slice(m.body).unwrap();
                j["status"].as_str()?.split(' ').next()?.parse().ok()
            })
            .collect()
    }

    fn numbered(n: u32) -> Vec<u32> {
        (0..n).collect()
    }

    #[test]
    fn a_stuck_disk_does_not_stop_the_bot() {
        let dir = folder("stuck");
        let v = viewer();
        let mut rec = FeedRecorder::start(&v, &dir);
        let faults = Faults::of(&dir);
        std::thread::scope(|s| {
            let stuck = faults.stick();
            let on = returns(s, || (0..300).for_each(|i| frame(&v, i)));
            let ended = returns(s, || rec.end());
            drop(stuck);
            assert!(on && ended, "{on} {ended}");
        });
        // all it got before its end is in the file
        let meta = rec.stop();
        assert_eq!(numbers(&dir, &meta.name), numbered(300));
        let on_disk = list_recordings(&dir).remove(0);
        let sizes = |m: &ReplayMeta| (m.name.clone(), m.frames, m.raw, m.bytes, m.end.is_some());
        assert_eq!(sizes(&on_disk), sizes(&meta));
        assert!(on_disk.end.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A disk that stays stuck does not fill the memory either: the recording ends, and has no
    /// hole before its end.
    #[test]
    fn a_disk_that_stays_stuck_ends_the_recording() {
        let dir = folder("behind");
        let v = viewer();
        let mut rec = FeedRecorder::start(&v, &dir);
        let faults = Faults::of(&dir);
        let stuck = faults.stick();
        (0..3000).for_each(|i| frame(&v, i));
        assert!(!rec.running());
        assert!(lock(&rec.state).queued.load(Ordering::Relaxed) < MAX_QUEUE + 10_000);
        drop(stuck);
        let meta = rec.stop();
        let n = numbers(&dir, &meta.name).len() as u32;
        assert!((500..2900).contains(&n), "{n}");
        assert_eq!(numbers(&dir, &meta.name), numbered(n));
        assert!(meta.end.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What a killed process leaves: a file without its end, up to the last flush.
    #[test]
    fn a_recording_plays_before_it_ends() {
        let dir = folder("killed");
        let v = viewer();
        let mut rec = FeedRecorder::start(&v, &dir);
        (0..20).for_each(|i| frame(&v, i));
        let end = Instant::now() + Duration::from_secs(9);
        while numbers(&dir, &rec.meta().name).len() < 20 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(numbers(&dir, &rec.meta().name), numbered(20));
        std::thread::sleep(Duration::from_millis(200));
        let now = list_recordings(&dir).remove(0);
        assert_eq!((now.frames, now.end), (rec.meta().frames, None));
        rec.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recording_has_a_thread_only_on_disk() {
        let dir = folder("thread");
        let mut rec = FeedRecorder::in_memory(&viewer(), &dir);
        assert!(lock(&rec.writer).is_none());
        assert!(!rec.spill(None).is_empty());
        assert!(lock(&rec.writer).is_some());
        // (a recording that ends by itself does not keep its thread; a busy disk takes long to sync)
        rec.end();
        let end = Instant::now() + Duration::from_secs(300);
        while !lock(&rec.writer).as_ref().unwrap().is_finished() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(lock(&rec.writer).as_ref().unwrap().is_finished());
        rec.stop();
        assert!(lock(&rec.writer).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_disk_keeps_no_empty_clip() {
        let dir = folder("full");
        let v = viewer();
        let faults = Faults::of(&dir);
        let rec = FeedRecorder::in_memory(&v, &dir);
        (0..100).for_each(|i| frame(&v, i));
        faults.fill(true);
        assert_eq!(rec.spill(Some("player near")), "");
        assert!(!rec.running());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

        // one under way ends, and plays up to there
        faults.fill(false);
        let mut rec = FeedRecorder::start(&v, &dir);
        (100..200).for_each(|i| frame(&v, i));
        faults.fill(true);
        let end = Instant::now() + Duration::from_secs(20);
        for i in 200.. {
            if !rec.running() || Instant::now() > end {
                break;
            }
            frame(&v, i);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!rec.running());
        // (the snapshot at its start has the last state from before)
        let n = numbers(&dir, &rec.stop().name);
        assert!(n.iter().copied().eq(99..99 + n.len() as u32), "{n:?}");
        faults.fill(false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The cost of a frame on the bot's thread.
    #[test]
    #[ignore = "a measurement"]
    fn cost_of_a_frame() {
        let dir = folder("cost");
        let v = viewer();
        let mut rec = FeedRecorder::start(&v, &dir);
        let mut out = RecOut(Arc::clone(&rec.state));
        let mut body = Vec::new();
        for i in 0..2000u64 {
            body.extend_from_slice(&(i.wrapping_mul(0x9e37_79b9) >> 7).to_le_bytes()[..3]);
        }
        let mut times: Vec<f64> = (0..5000)
            .map(|i| {
                let mut f = vec![0xf0];
                let from = i % 500;
                f.extend_from_slice(&2000u32.to_le_bytes());
                f.extend_from_slice(&body[from..from + 2000]);
                let f = Bytes::from(f);
                std::thread::sleep(Duration::from_micros(200));
                let t = Instant::now();
                assert!(out.send(f));
                t.elapsed().as_secs_f64() * 1e6
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "COST mean {:.1} us, median {:.1}, p99 {:.1}, max {:.1}",
            times.iter().sum::<f64>() / 5000.0,
            times[2500],
            times[4950],
            times[4999]
        );
        rec.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Noise, as a deflated column is for gzip.
    fn noise(seed: u64, bytes: usize) -> Bytes {
        let mut x = seed + 1;
        let next = || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (x >> 56) as u8
        };
        std::iter::repeat_with(next).take(bytes).collect()
    }

    /// What the dash cam's next segment costs the bot's thread, which waits for the hub meanwhile:
    /// all columns in view at once (225 of 7 KB).
    #[test]
    #[ignore = "a measurement"]
    fn cost_of_a_segments_start() {
        let mut rec = FeedRecorder::in_memory(&viewer(), folder("segment"));
        let columns: Vec<Bytes> = (0..225).map(|i| noise(i, 7000)).collect();
        let mut out = RecOut(Arc::clone(&rec.state));
        let t = Instant::now();
        for c in &columns {
            assert!(out.send(c.clone()));
        }
        println!("COST {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
        rec.stop();
    }

    /// A process that is killed while a clip goes to the disk leaves the file with its meta.
    #[test]
    fn a_clip_has_its_meta_from_the_beginning() {
        let dir = folder("meta");
        let v = viewer();
        let rec = FeedRecorder::in_memory(&v, &dir);
        (0..50).for_each(|i| frame(&v, i));
        let want = rec.meta();
        let faults = Faults::of(&dir);
        std::thread::scope(|s| {
            let stuck = faults.stick();
            let clip = s.spawn(|| rec.spill(Some("player near")));
            let end = Instant::now() + Duration::from_secs(5);
            let meta = || (list_recordings(&dir).into_iter()).find(|m| m.frames > 0);
            while meta().is_none() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            let (found, done) = (meta(), clip.is_finished());
            drop(stuck);
            let name = clip.join().unwrap();
            assert!(!done);
            let found = found.expect("no meta file");
            assert_eq!(found.name, name);
            // (reading a number back from JSON can be off in its last bit)
            assert!((found.start - want.start).abs() < 1e-3);
            assert_eq!(found.note.as_deref(), Some("player near"));
        });
        drop(rec);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Waits until nothing is being compressed (there are seconds between two of these in a session).
    fn rested(rec: &FeedRecorder) {
        let g = lock(&rec.state);
        let bell = Arc::clone(&g.bell);
        drop(bell.wait_while(g, |g| g.packing).unwrap());
    }

    /// A long segment among a crowd (4 minutes, 200 mobs that move every tick) takes the memory that one
    /// takes whose frames are compressed at once, and a few MB. It plays as it was.
    #[test]
    fn a_crowded_segment_is_compressed_on_the_way() {
        let dir = folder("crowd");
        let mut rec = FeedRecorder::in_memory(&viewer(), &dir);
        let mut out = RecOut(Arc::clone(&rec.state));
        let (mut x, mut at) = (1u64, vec![[0.0f64; 2]; 200]);
        let mut step = || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((x >> 40) as f64 / f64::from(1 << 24) - 0.5) * 0.4
        };
        let mut at_once = encoder();
        let (mut raw, mut most, mut slowest) = (0, 0, Duration::ZERO);
        let first = {
            let g = lock(&rec.state);
            g.meta.frames as usize
        };
        let mut sent = Vec::new();
        for tick in 0..4800u32 {
            let mut w = crate::protocol::Writer::default();
            let m = w.begin(s::MOVES);
            w.u16(200);
            for (id, p) in at.iter_mut().enumerate() {
                *p = [p[0] + step(), p[1] + step()];
                w.u32(id as u32).f64(p[0]).f64(64.0).f64(p[1]);
                w.f32(step() as f32).f32(0.0).f32(0.0);
            }
            w.end(m);
            let f = Bytes::from(w.into_vec());
            write_record(&mut at_once, tick * 50, &f).unwrap();
            raw += f.len();
            if tick % 97 == 0 {
                sent.push((first + tick as usize, f.clone()));
            }
            let t = Instant::now();
            assert!(out.send(f));
            slowest = slowest.max(t.elapsed());
            let g = lock(&rec.state);
            most = most.max(g.raw + g.packed);
            drop(g);
            rested(&rec);
        }
        let before = at_once.get_ref().bytes as usize;
        println!(
            "HELD raw {} KB, compressed at once {} KB, at most {} KB; slowest frame {slowest:?}",
            raw >> 10,
            before >> 10,
            most >> 10
        );
        assert!(most < before + PACK_AT + (1 << 20), "{most} for {before}");
        assert!(raw > before + 2 * PACK_AT, "the test shows nothing");

        let name = rec.spill(None);
        let meta = rec.stop();
        let frames = read_recording(&dir.join(format!("{name}.rec"))).unwrap();
        assert_eq!(frames.len() as u64, meta.frames);
        for (i, f) in sent {
            assert_eq!(frames[i].1, f, "frame {i}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Compressed or not, one in memory ends at [`MAX_HELD`] and then holds nothing.
    #[test]
    fn a_recording_in_memory_has_a_limit() {
        for paced in [true, false] {
            let rec = FeedRecorder::in_memory(&viewer(), folder("limit"));
            let mut out = RecOut(Arc::clone(&rec.state));
            let f = noise(1, 1 << 20);
            let mut sent = 0;
            while out.send([&f[sent..], &f[..sent]].concat().into()) {
                sent += 1;
                let g = lock(&rec.state);
                assert!(g.raw + g.packed <= MAX_HELD);
                drop(g);
                if paced {
                    rested(&rec);
                }
                assert!(sent < 200);
            }
            // (noise does not get smaller; a frame that waits counts twice)
            let least = if paced { 55 } else { 25 };
            assert!((least..=64).contains(&sent), "{sent} MB");
            rested(&rec);
            let g = lock(&rec.state);
            assert!(!g.packing && g.gz.is_none() && g.waiting.is_empty());
            assert_eq!(g.raw + g.packed, 0);
            drop(g);
            assert_eq!(rec.spill(None), "");
        }
    }

    /// A clip, an end and a drop while the thread compresses; and a thread that panics.
    #[test]
    fn a_recording_may_go_on_while_it_is_compressed() {
        let dir = folder("packing");
        let v = viewer();
        let fill = |rec: &FeedRecorder| {
            let mut out = RecOut(Arc::clone(&rec.state));
            (0..8).for_each(|i| assert!(out.send(noise(i, 1 << 20))));
        };
        let mut rec = FeedRecorder::in_memory(&v, &dir);
        let first = lock(&rec.state).meta.frames as usize;
        fill(&rec);
        let name = rec.spill(Some("now"));
        assert!(RecOut(Arc::clone(&rec.state)).send(noise(8, 1000)));
        let meta = rec.stop();
        let frames = read_recording(&dir.join(format!("{name}.rec"))).unwrap();
        assert_eq!((frames.len(), meta.frames as usize), (first + 9, first + 9));
        for (i, (_, f)) in frames[first..first + 8].iter().enumerate() {
            assert_eq!(*f, noise(i as u64, 1 << 20), "frame {i}");
        }
        assert_eq!(frames[first + 8].1, noise(8, 1000));

        let rec = FeedRecorder::in_memory(&v, &dir);
        let state = Arc::clone(&rec.state);
        fill(&rec);
        drop(rec);
        let g = lock(&state);
        let bell = Arc::clone(&g.bell);
        let g = bell.wait_while(g, |g| g.packing).unwrap();
        assert!(g.closed() && g.gz.is_none() && g.waiting.is_empty());
        drop(g);

        // (a build without debug assertions does not check the sum)
        if cfg!(debug_assertions) {
            let rec = FeedRecorder::in_memory(&v, &dir);
            {
                // (a sum that does not fit: the thread panics over it)
                let mut g = lock(&rec.state);
                g.waiting.push(Queued {
                    ms: 0,
                    start: (0.0, None),
                    frame: noise(1, 1000),
                });
                g.raw = 0;
                g.packing = true;
            }
            let state = Arc::clone(&rec.state);
            assert!(std::thread::spawn(move || pack(&state)).join().is_err());
            assert!(!rec.running());
            assert_eq!(rec.spill(None), "");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The bot's thread hands over the frames the feed made, not copies and nothing compressed: that
    /// is for the recording's threads.
    #[test]
    fn a_recording_in_memory_shares_its_frames() {
        let dir = folder("shared");
        let v = viewer();
        let mut rec = FeedRecorder::in_memory(&v, &dir);
        let first = lock(&rec.state).waiting.len();
        // (a message of a type nobody knows)
        let head = [&[0xf0][..], &7000u32.to_le_bytes()].concat();
        let f = Bytes::from([&head[..], &noise(1, 7000)].concat());
        assert!(RecOut(Arc::clone(&rec.state)).send(f.clone()));
        {
            let g = lock(&rec.state);
            assert_eq!(g.waiting[first].frame.as_ptr(), f.as_ptr());
            // (of the disk's queue they take nothing: that may be shorter than they are)
            assert_eq!(g.queued.load(Ordering::Relaxed), 0);
        }
        let name = rec.spill(None);
        frame(&v, 7);
        let meta = rec.stop();
        assert_eq!((&meta.name, meta.end.is_some()), (&name, true));
        let frames = read_recording(&dir.join(format!("{name}.rec"))).unwrap();
        assert_eq!(frames.len() as u64, meta.frames);
        assert_eq!(frames[first].1, f);
        let raw: usize = frames.iter().map(|(_, f)| f.len() + 8).sum();
        assert_eq!(raw as u64, meta.raw);
        assert_eq!(numbers(&dir, &name).last(), Some(&7));

        // one that ends without having been asked for keeps nothing
        let rec = FeedRecorder::in_memory(&v, &dir);
        rec.end();
        assert!(lock(&rec.state).waiting.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names() {
        assert!(valid_recording_name("2026-11-05_14-03"));
        assert!(valid_recording_name("2026-11-05_14-03-2"));
        assert!(!valid_recording_name("2026-11-05_14-03-"));
        assert!(!valid_recording_name("../etc/passwd"));
        assert!(!valid_recording_name("2026-11-05_14-03.rec"));
        assert_eq!(stamp(0.0), "1970-01-01_00-00");
        assert_eq!(stamp(1_762_351_380_000.0), "2025-11-05_14-03");
        // a time every 61 days and 7 minutes over 50 years, leap days on the way
        for i in 0..300 {
            let ms = f64::from(i) * 61.0 * 86_400_000.0 + f64::from(i) * 420_000.0;
            assert_eq!(stamp_ms(&stamp(ms)), ms);
        }
        assert_eq!(stamp(stamp_ms("2028-02-29_23-59-3")), "2028-02-29_23-59");
    }

    /// An empty folder of its own.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ghast-record-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn viewer() -> Viewer {
        Viewer::new_inline(crate::ViewerConfig::new("Bot"))
    }

    fn names_in(dir: &Path) -> Vec<String> {
        list_recordings(dir).into_iter().map(|m| m.name).collect()
    }

    /// Sets the time the recording was last written.
    fn written(dir: &Path, name: &str, ago: Duration) {
        let f = File::options()
            .write(true)
            .open(dir.join(format!("{name}.rec")))
            .unwrap();
        f.set_modified(SystemTime::now() - ago).unwrap();
    }

    #[test]
    fn a_recording_with_a_torn_or_missing_meta_is_listed_and_pruned() {
        let dir = folder("torn");
        let v = viewer();
        let [torn, lost] = [(); 2].map(|()| FeedRecorder::start(&v, &dir).stop());
        std::fs::write(dir.join(format!("{}.json", torn.name)), b"{\"name\":\"20").unwrap();
        std::fs::remove_file(dir.join(format!("{}.json", lost.name))).unwrap();
        let list = list_recordings(&dir);
        assert_eq!(list.len(), 2, "{list:?}");
        for m in &list {
            assert_eq!(stamp(m.start), m.name[..16]);
            assert!(m.bytes > 0);
        }
        for m in [&torn, &lost] {
            written(&dir, &m.name, Duration::from_secs(3600));
        }
        assert_eq!(prune_recordings(&dir, 0, Duration::MAX, None).len(), 2);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pruning_spares_recordings_under_way() {
        let dir = folder("running");
        let v = viewer();
        let done = FeedRecorder::start(&v, &dir).stop();
        let mut other = FeedRecorder::start(&v, &dir);
        assert_eq!(
            prune_recordings(&dir, 0, Duration::MAX, None),
            [done.name.as_str()]
        );
        assert_eq!(names_in(&dir), [other.meta().name]);
        // one a crash cut off is not written any more
        written(&dir, &other.meta().name, Duration::from_secs(3600));
        assert_eq!(prune_recordings(&dir, 0, Duration::MAX, None).len(), 1);
        other.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recordings_started_together_do_not_share_a_file() {
        let dir = folder("together");
        let names: HashSet<String> = std::thread::scope(|s| {
            let runs: Vec<_> = (0..8)
                .map(|_| s.spawn(|| FeedRecorder::start(&viewer(), &dir).stop().name))
                .collect();
            runs.into_iter().map(|r| r.join().unwrap()).collect()
        });
        assert_eq!(names.len(), 8, "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
