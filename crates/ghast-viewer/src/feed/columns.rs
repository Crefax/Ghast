//! Chunk columns: which ones are loaded, their cached encodings, and what changes in them.
//!
//! The tick thread takes a cheap snapshot of a column (`ghast_world::ColumnSnapshot`); packing,
//! reading its block entities and deflating happen on the column worker. An encoding stays valid
//! until a packet or a block change touches the column, whether the column is in view or not.

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::Bytes;
use ghast_client::connect::Socks5Proxy;
use ghast_world::paletted::Storage;
use ghast_world::{ColumnSnapshot, SnapshotBiomes};

use super::columns1::OldColumn;
use super::{BotView, Feed, Notice};
use crate::protocol::{Writer, s};
use crate::protocol2::{self as p2, Biomes, Cells, ColumnBody, PackedCells, Pos};
use crate::skins::SkinStore;
use crate::tiles::is_head_or_banner;
use crate::tiles2;
use crate::version::{Change, Version};

/// A column to be encoded and deflated off the tick thread.
pub struct ColumnJob {
    cx: i32,
    cz: i32,
    version: u32,
    body: Body,
}

enum Body {
    /// Wire revision 1.
    Old(Box<OldColumn>),
    New(NewColumn),
    #[cfg(test)]
    Broken,
}

/// A column of wire revision 2.
struct NewColumn {
    column: ColumnSnapshot,
    version: &'static Version,
    skins: Arc<SkinStore>,
    proxy: Option<Socks5Proxy>,
}

/// The result of a [`ColumnJob`].
pub struct Encoded {
    cx: i32,
    cz: i32,
    version: u32,
    /// The `COLUMN` (revision 1: `CHUNK`) message, `None` when that panicked.
    frame: Option<Bytes>,
    /// Skin URLs that are being downloaded for the head at a position.
    heads: Vec<(String, Pos)>,
}

impl ColumnJob {
    /// A column whose encoding panics.
    #[cfg(test)]
    pub(super) fn broken(mut self) -> Self {
        self.body = Body::Broken;
        self
    }

    /// Encodes and deflates (about a millisecond).
    #[must_use]
    pub fn encode(self) -> Encoded {
        let (cx, cz) = (self.cx, self.cz);
        let encode = || match &self.body {
            Body::Old(c) => (c.encode(cx, cz), Vec::new()),
            Body::New(c) => c.encode(cx, cz),
            #[cfg(test)]
            Body::Broken => panic!("a test's column"),
        };
        let (frame, heads) = match catch_unwind(AssertUnwindSafe(encode)) {
            Ok((frame, heads)) => (Some(frame), heads),
            Err(_) => {
                static TOLD: AtomicBool = AtomicBool::new(false);
                if !TOLD.swap(true, Ordering::Relaxed) {
                    log::error!("[viewer] column {cx} {cz} panicked: pages do not show it");
                }
                (None, Vec::new())
            }
        };
        Encoded {
            cx,
            cz,
            version: self.version,
            frame,
            heads,
        }
    }
}

impl NewColumn {
    fn encode(&self, cx: i32, cz: i32) -> (Bytes, Vec<(String, Pos)>) {
        let c = &self.column;
        let mut heads = Vec::new();
        let tiles = c
            .block_entities()
            .filter_map(|(at, be)| {
                let state = u32::from(c.raw(at[0], at[1], at[2])?);
                let tile = tiles2::tile(self.version, state, be, |url| {
                    head_skin(&self.skins, self.proxy.as_ref(), url, at, &mut heads)
                })?;
                Some((at, tile.to_string().into_bytes()))
            })
            .collect();
        let body = with_biomes(c.biomes(), |biomes| {
            p2::encode_column(&ColumnBody {
                min_section: c.min_y() >> 4,
                sections: c.sections().iter().map(cells).collect(),
                biomes,
                tiles,
            })
        });
        (packed(p2::s::COLUMN, (cx, cz), &body), heads)
    }
}

/// A `COLUMN` or `BIOMES` message of a body.
fn packed(ty: u8, at: (i32, i32), body: &[u8]) -> Bytes {
    let z = deflate_raw(body);
    let mut w = Writer::with_capacity(z.len() + 16);
    p2::write_packed(&mut w, ty, at, &z);
    Bytes::from(w.into_vec())
}

fn cells(s: &ghast_world::Section) -> Cells<'_> {
    match s.storage() {
        Storage::Uniform(v) => Cells::Uniform(v),
        Storage::Packed {
            bits,
            palette,
            words,
        } => Cells::Packed {
            bits: bits as u8,
            palette,
            words,
        },
        Storage::Direct(v) => Cells::Direct(v),
        _ => Cells::Uniform(0),
    }
}

/// Calls `f` with the biomes as they go on the wire (packed here where the world does not).
fn with_biomes<T>(b: &SnapshotBiomes, f: impl FnOnce(Biomes<'_>) -> T) -> T {
    match b {
        SnapshotBiomes::Flat(ids) => {
            let ids: Vec<u16> = ids.iter().map(|&b| u16::from(b)).collect();
            f(Biomes::Flat(PackedCells::new(&ids).as_cells()))
        }
        SnapshotBiomes::Cells(ids) => {
            let packed: Vec<PackedCells> = ids.chunks(64).map(PackedCells::new).collect();
            f(Biomes::Cells(
                packed.iter().map(PackedCells::as_cells).collect(),
            ))
        }
        SnapshotBiomes::Blocks(sections) => f(Biomes::Blocks(sections.iter().map(cells).collect())),
        _ => f(Biomes::None),
    }
}

/// The served path of the skin at `url`; when it is still to come it is noted in `heads`.
fn head_skin(
    skins: &Arc<SkinStore>,
    proxy: Option<&Socks5Proxy>,
    url: &str,
    at: Pos,
    heads: &mut Vec<(String, Pos)>,
) -> Option<String> {
    let path = skins.ready(url);
    if path.is_none() && skins.wait_for(url, proxy) {
        heads.push((url.to_string(), at));
    }
    path
}

pub(super) fn deflate_raw(b: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut e = flate2::write::DeflateEncoder::new(
        Vec::with_capacity(b.len() / 4 + 64),
        flate2::Compression::new(6),
    );
    // writing to a Vec cannot fail
    let _ = e.write_all(b);
    e.finish().unwrap_or_default()
}

/// A column's state in the cache.
#[derive(Debug, Clone)]
pub enum ColumnSlot {
    /// The current encoding.
    Ready(Bytes),
    /// Being encoded (or asked for; it is encoded at the next tick).
    Pending,
    /// Not loaded.
    Missing,
}

#[derive(Debug, Clone)]
pub(super) enum Cached {
    Requested(u32),
    Encoding(u32),
    Done(u32, Bytes),
    /// It cannot be encoded: as good as not loaded, until it changes.
    Failed(u32),
}

/// Columns handed to the worker per tick at most: a snapshot costs microseconds, but revision 1
/// copies every block here.
const MAX_JOBS: usize = 64;
const MAX_OLD_JOBS: usize = 8;
/// Time a tick may spend copying columns for encoding.
const ENCODE_BUDGET_US: u128 = 4000;
/// Every so many ticks the loaded columns are looked through without a reason.
const SCAN_TICKS: u64 = 20;

impl Feed {
    /// A column's content changed: forget its encoding (pages are told at the next tick).
    pub(super) fn column_dirty(&mut self, cx: i32, cz: i32) {
        self.stale(cx, cz);
        self.changed_cols.insert((cx, cz));
        self.scan = true;
    }

    /// The encoding of a column is old (a page that has the column was told what changed).
    pub(super) fn stale(&mut self, cx: i32, cz: i32) {
        self.version_count += 1;
        self.versions.insert((cx, cz), self.version_count);
        self.cache.remove(&(cx, cz));
    }

    fn column_version(&self, at: (i32, i32)) -> u32 {
        self.versions
            .get(&at)
            .copied()
            .unwrap_or(self.first_version)
    }

    /// Updates were lost: no encoding can be trusted, every page gets every column again.
    pub(super) fn all_columns_dirty(&mut self) {
        for (cx, cz) in self.cache.keys().copied().collect::<Vec<_>>() {
            self.stale(cx, cz);
        }
        for (cx, cz) in self.loaded.clone() {
            self.column_dirty(cx, cz);
        }
    }

    /// Finds the columns that came into view, were loaded or unloaded. Looks only when there is a
    /// reason to: the bot changed column, a column packet came, or their number changed.
    pub(super) fn scan_columns(&mut self, v: &dyn BotView, notices: &mut Vec<Notice>) {
        let Some((bx, bz)) = self.center else { return };
        let count = v.loaded_columns();
        let due = self.scan
            || self.scanned != Some((bx, bz, count))
            || count.is_none()
            || self.ticks.is_multiple_of(SCAN_TICKS);
        if !due {
            return;
        }
        self.scan = false;
        self.scanned = Some((bx, bz, count));
        let vd = self.cfg.view_distance;
        let mut now = HashSet::with_capacity(self.loaded.len() + 8);
        for dx in -vd + 1..vd {
            for dz in -vd + 1..vd {
                let k = (bx + dx, bz + dz);
                if v.is_column_loaded(k.0, k.1) {
                    now.insert(k);
                    if !self.loaded.contains(&k) {
                        // (an encoding from the last time it was in view is still good: whatever
                        // touched the column since made it stale)
                        self.changed_cols.remove(&k);
                        notices.push(Notice::ColumnChanged(k.0, k.1));
                        // (a page forgot its lids when it went out of view)
                        let all = self.chests.iter().map(|(&(x, y, z), &n)| (x, y, z, n));
                        (self.chest_dirty).extend(all.filter(|l| (l.0 >> 4, l.2 >> 4) == k));
                    }
                }
            }
        }
        for &k in &self.loaded {
            if !now.contains(&k) && (k.0 - bx).abs() < vd && (k.1 - bz).abs() < vd {
                self.cache.remove(&k);
                notices.push(Notice::ColumnUnloaded(k.0, k.1));
            }
        }
        // (the server says nothing of a chest in a column the bot does not have)
        (self.chests).retain(|&(x, _, z), _| v.is_column_loaded(x >> 4, z >> 4));
        self.loaded = now;
    }

    /// The cache slot of a column, asking for an encoding when there is none.
    pub fn column(&mut self, cx: i32, cz: i32) -> ColumnSlot {
        let k = (cx, cz);
        if !self.loaded.contains(&k) {
            return ColumnSlot::Missing;
        }
        let version = self.column_version(k);
        match self.cache.get(&k) {
            Some(Cached::Done(v, f)) if *v == version => ColumnSlot::Ready(f.clone()),
            Some(Cached::Requested(v) | Cached::Encoding(v)) if *v == version => {
                ColumnSlot::Pending
            }
            Some(Cached::Failed(v)) if *v == version => ColumnSlot::Missing,
            _ => {
                self.cache.insert(k, Cached::Requested(version));
                self.requests.push_back(k);
                ColumnSlot::Pending
            }
        }
    }

    /// Whether `frame` is still the current encoding of the column.
    #[must_use]
    pub fn is_current(&self, cx: i32, cz: i32, frame: &Bytes) -> bool {
        let version = self.column_version((cx, cz));
        matches!(self.cache.get(&(cx, cz)), Some(Cached::Done(v, f)) if *v == version && f.as_ptr() == frame.as_ptr())
    }

    /// Takes the requested columns out of the world (within the tick's time budget) for encoding.
    pub fn take_jobs(&mut self, v: &dyn BotView) -> Vec<ColumnJob> {
        let mut jobs = Vec::new();
        let most = if self.rev2 { MAX_JOBS } else { MAX_OLD_JOBS };
        let t0 = std::time::Instant::now();
        while let Some(k) = self.requests.pop_front() {
            let version = self.column_version(k);
            if !matches!(self.cache.get(&k), Some(Cached::Requested(r)) if *r == version) {
                continue;
            }
            let body = if !self.loaded.contains(&k) {
                None
            } else if self.rev2 {
                self.new_column(v, k.0, k.1).map(Body::New)
            } else {
                Some(Body::Old(Box::new(self.old_column(v, k.0, k.1))))
            };
            let Some(body) = body else {
                self.cache.remove(&k);
                continue;
            };
            jobs.push(ColumnJob {
                cx: k.0,
                cz: k.1,
                version,
                body,
            });
            self.cache.insert(k, Cached::Encoding(version));
            if jobs.len() >= most
                || (!self.cfg.unbudgeted && t0.elapsed().as_micros() > ENCODE_BUDGET_US)
            {
                break;
            }
        }
        jobs
    }

    fn new_column(&self, v: &dyn BotView, cx: i32, cz: i32) -> Option<NewColumn> {
        Some(NewColumn {
            column: v.column_snapshot(cx, cz)?,
            version: self.version?,
            skins: Arc::clone(&self.skins),
            proxy: self.skin_proxy.clone(),
        })
    }

    /// An encoding finished: keeps it when the column did not change meanwhile (else asks again).
    /// Returns whether pages may have something new to send.
    pub fn finish(&mut self, e: Encoded) -> bool {
        let k = (e.cx, e.cz);
        let current = self.column_version(k);
        let kept = match self.cache.get(&k) {
            Some(Cached::Encoding(v)) if *v == e.version && e.version == current => {
                self.encoded_bytes += e.frame.as_ref().map_or(0, |f| f.len() as u64);
                let done = match e.frame {
                    Some(frame) => Cached::Done(e.version, frame),
                    None => Cached::Failed(e.version),
                };
                self.cache.insert(k, done);
                true
            }
            Some(Cached::Encoding(v)) if *v == e.version => {
                // changed while encoding: again at the next tick
                if self.loaded.contains(&k) {
                    self.cache.insert(k, Cached::Requested(current));
                    self.requests.push_back(k);
                } else {
                    self.cache.remove(&k);
                }
                false
            }
            _ => false,
        };
        if kept {
            self.wait_for_heads(e.heads);
        }
        kept
    }

    /// Notes which heads show a skin that is being downloaded.
    pub(super) fn wait_for_heads(&mut self, heads: impl IntoIterator<Item = (String, Pos)>) {
        for (url, at) in heads {
            self.head_waits.entry(url).or_default().insert(at);
        }
    }

    /// Forgets cached encodings of columns no page can see any more.
    pub(super) fn prune_far(&mut self) {
        let Some((bx, bz)) = self.center else { return };
        // (a server can name any column, also one at the end of the numbers)
        let far = |k: &(i32, i32)| k.0.abs_diff(bx).max(k.1.abs_diff(bz)) > 13;
        self.cache.retain(|k, _| !far(k));
        self.versions.retain(|k, _| !far(k));
        self.head_fails.retain(|_, heads| {
            heads.retain(|at| !far(&(at[0] >> 4, at[2] >> 4)));
            !heads.is_empty()
        });
    }

    // ---- changes in columns --------------------------------------------------------------------

    /// Revision 2: what a raw packet of the world changes. `false`: it is another packet.
    pub(super) fn world_packet(&mut self, id: i32, body: &Bytes, v: &dyn BotView) -> bool {
        let Some(version) = self.version else {
            return false;
        };
        let mut changes = Vec::new();
        let known = version.changes(id, body, |c| changes.push(c));
        for c in changes {
            match c {
                Change::Column(cx, cz) => self.column_dirty(cx, cz),
                Change::Biomes(cx, cz) => {
                    self.stale(cx, cz);
                    self.biomes_dirty.insert((cx, cz));
                }
                Change::Tile(p) => {
                    let state = v.raw_block(p.x, p.y, p.z);
                    if state.is_some_and(|st| tiles2::has_tile((version.block)(st))) {
                        self.stale(p.x >> 4, p.z >> 4);
                        self.tiles_dirty.insert([p.x, p.y, p.z]);
                    }
                }
                Change::Event(p, a, b) => self.block_event(p, a, b, v),
                Change::Crack(miner, p, stage) => self.crack(miner, p, stage),
            }
        }
        known
    }

    /// A block changed.
    pub(super) fn block(&mut self, [x, y, z]: Pos, state: u32) {
        // a block that changed is not being broken any more
        self.breaking
            .retain(|_, (c, _)| !(c.0 == x && c.1 == y && c.2 == z));
        let k = (x >> 4, z >> 4);
        if let Some(version) = self.version.filter(|_| self.rev2) {
            self.changes.push(([x, y, z], state as u16));
            self.stale(k.0, k.1);
            // The page drops the tile of a block whose state changes. A sign broken and set again
            // within the tick has the state the page knows: what it shows now is always said.
            if tiles2::has_tile((version.block)(state)) {
                self.tiles_dirty.insert([x, y, z]);
            }
            return;
        }
        let Some(yy) = self.page_y(y) else { return };
        let st = self.page_state(state);
        self.blocks.push((x, yy, z, st));
        if is_head_or_banner(st) && self.map.is_some_and(|m| m.tile.is_some()) {
            // what it is goes with the column (before 1.13 a block entity packet follows)
            self.column_dirty(k.0, k.1);
            return;
        }
        self.stale(k.0, k.1);
    }

    /// Writes the block changes of a tick.
    pub(super) fn close_blocks(&mut self, v: &dyn BotView) {
        for part in self.blocks.chunks(0xffff) {
            let at = self.reliable.begin(s::BLOCKS);
            self.reliable.u16(part.len() as u16);
            for &(x, y, z, st) in part {
                self.reliable.i32(x).u8(y).i32(z).u16(st);
            }
            self.reliable.end(at);
        }
        self.blocks.clear();
        let Some(version) = self.version.filter(|_| self.rev2) else {
            return;
        };
        // block events are about the blocks before the changes
        p2::write_block_events(&mut self.reliable, &self.block_events);
        self.block_events.clear();
        p2::write_blocks(&mut self.reliable, &self.changes);
        self.changes.clear();
        if !self.tiles_dirty.is_empty() {
            let mut heads = Vec::new();
            let mut tiles: Vec<(Pos, Option<Vec<u8>>)> = Vec::new();
            for at in std::mem::take(&mut self.tiles_dirty) {
                let [x, y, z] = at;
                let Some(state) = v.raw_block(x, y, z) else {
                    continue;
                };
                let tile = v.block_entity_at(x, y, z).and_then(|be| {
                    tiles2::tile(version, state, be, |url| {
                        head_skin(&self.skins, self.skin_proxy.as_ref(), url, at, &mut heads)
                    })
                });
                tiles.push((at, tile.map(|t| t.to_string().into_bytes())));
            }
            p2::write_tiles(&mut self.reliable, &tiles);
            self.wait_for_heads(heads);
        }
        for (cx, cz) in std::mem::take(&mut self.biomes_dirty) {
            // (rare: an operator's command)
            if let Some(c) = v.column_snapshot(cx, cz) {
                let body = with_biomes(c.biomes(), |b| p2::encode_biomes(&b, c.sections().len()));
                self.reliable.bytes(&packed(p2::s::BIOMES, (cx, cz), &body));
            }
        }
    }
}
