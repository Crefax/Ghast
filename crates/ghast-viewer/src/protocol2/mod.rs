//! Wire revision 2 (see `docs/protocol.md`): message ids 32 and up, in the session version's own
//! ids and the world's own heights. Framing ([`Writer`], [`Reader`], [`messages`]) and the
//! messages both revisions share are [`crate::protocol`]'s.
//!
//! No I/O here: the feed fills the encoders, the decoders are for tests and for the seek
//! compactor of replays. The page's side is `web/src/shared/protocol2.ts`; `tests/frames2.rs` and
//! the web tests read the same bytes.
//!
//! [`messages`]: crate::protocol::messages

mod column;
mod live;

pub use column::{
    Biomes, Cells, Column, ColumnBody, PackedCells, decode_biomes, decode_column, encode_biomes,
    encode_column,
};
pub use live::{
    CHAT_LINES, PATCHES, Panel, Spawn, Status, compose, diff, merge, merge_chat, read_entity_json,
    snapshot, tables, write_entity_json,
};

use crate::protocol::{Reader, Truncated, Writer};

/// The revision `HELLO` names.
pub const PROTOCOL: u32 = 2;

/// Server → page message types of revision 2. `HELLO`, `STATE`, `UNLOAD`, `POSE`, `MOVES`, `REMOVE`,
/// `TIME`, … keep their ids and layouts ([`crate::protocol::s`]).
pub mod s {
    /// The dimension: json, first after every `RESET`.
    pub const WORLD: u8 = 32;
    pub const COLUMN: u8 = 33;
    pub const BLOCKS2: u8 = 34;
    pub const TILES: u8 = 35;
    // 36 was planned for light, which the page computes
    pub const BIOMES: u8 = 37;
    pub const CRACKS2: u8 = 38;
    pub const SPAWN2: u8 = 39;
    pub const META: u8 = 40;
    pub const EQUIP2: u8 = 41;
    pub const INVENTORY2: u8 = 42;
    pub const WINDOW: u8 = 43;
    pub const STATUS: u8 = 44;
    pub const EFFECTS: u8 = 45;
    pub const TABLIST: u8 = 46;
    pub const TEAMS: u8 = 47;
    pub const SCORES: u8 = 48;
    pub const BOSSBARS: u8 = 49;
    pub const TITLE: u8 = 50;
    pub const ACTIONBAR: u8 = 51;
    pub const CHAT: u8 = 52;
    pub const COOLDOWNS: u8 = 53;
    pub const BLOCKEVENT: u8 = 54;
    pub const LIDS: u8 = 55;
    pub const COLUMNS_DONE: u8 = 56;
    pub const PARTICLES2: u8 = 57;
    pub const WORLDEVENT: u8 = 58;
    pub const BLAST: u8 = 59;
    /// What the bot's program shows in the world: a patch, but gone with the world at a `RESET`.
    pub const DRAW: u8 = 60;
    /// The world border: json, replaces the last one, gone with the world at a `RESET`.
    pub const BORDER: u8 = 61;
}

/// What a page can do without, as bits of the page's `WANT`. The world, the entities and the pose
/// always come.
pub mod channel {
    /// `STATUS`, `INVENTORY2`, `WINDOW`, `EFFECTS`, `COOLDOWNS`.
    pub const HUD: u32 = 1;
    /// `TABLIST`, `TEAMS`, `SCORES`, `BOSSBARS`, `TITLE`, `ACTIONBAR`, `CHAT`.
    pub const SOCIAL: u32 = 2;
    /// Particles.
    pub const FX: u32 = 4;
    pub const ALL: u32 = HUD | SOCIAL | FX;
}

/// A block position in the world.
pub type Pos = [i32; 3];

fn write_pos(w: &mut Writer, [x, y, z]: Pos) {
    // (no dimension reaches past ±2048)
    let y = y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    w.i32(x).u16(y as u16).i32(z);
}

fn read_pos(r: &mut Reader<'_>) -> Result<Pos, Truncated> {
    Ok([r.i32()?, i32::from(r.u16()? as i16), r.i32()?])
}

/// Messages of type `ty` holding a `u16` count and `list`, as many as the count needs.
fn write_list<T>(w: &mut Writer, ty: u8, list: &[T], mut one: impl FnMut(&mut Writer, &T)) {
    for part in list.chunks(0xffff) {
        let at = w.begin(ty);
        w.u16(part.len() as u16);
        for t in part {
            one(w, t);
        }
        w.end(at);
    }
}

fn read_list<T>(
    r: &mut Reader<'_>,
    mut one: impl FnMut(&mut Reader<'_>) -> Result<T, Truncated>,
) -> Result<Vec<T>, Truncated> {
    (0..r.u16()?).map(|_| one(r)).collect()
}

/// `COLUMN` or `BIOMES` of a column whose body is already deflated (raw deflate).
pub fn write_packed(w: &mut Writer, ty: u8, (cx, cz): (i32, i32), deflated: &[u8]) {
    let at = w.begin(ty);
    w.i32(cx).i32(cz).u8(1).bytes(deflated);
    w.end(at);
}

/// `BLOCKS2`: the new states of `changes` (in the order they happened: the last one at a position
/// counts), grouped by section.
pub fn write_blocks(w: &mut Writer, changes: &[(Pos, u16)]) {
    if changes.is_empty() {
        return;
    }
    // (section, index in it, state); a stable sort keeps the order of changes at one position
    let mut all: Vec<([i32; 3], u16, u16)> = (changes.iter())
        .map(|&([x, y, z], st)| {
            let i = (x & 15) | ((z & 15) << 4) | ((y & 15) << 8);
            ([x >> 4, z >> 4, y >> 4], i as u16, st)
        })
        .collect();
    all.sort_by_key(|c| (c.0, c.1));
    all.dedup_by(|later, first| {
        let same = (later.0, later.1) == (first.0, first.1);
        if same {
            first.2 = later.2;
        }
        same
    });
    let sections: Vec<_> = all.chunk_by(|a, b| a.0 == b.0).collect();
    write_list(w, s::BLOCKS2, &sections, |w, list| {
        let [cx, cz, sy] = list[0].0;
        w.i32(cx).u8(sy as i8 as u8).i32(cz).u16(list.len() as u16);
        for &(_, i, st) in *list {
            w.u16(i).u16(st);
        }
    });
}

/// The changes in the payload of a `BLOCKS2`.
pub fn read_blocks(r: &mut Reader<'_>) -> Result<Vec<(Pos, u16)>, Truncated> {
    let mut out = Vec::new();
    for _ in 0..r.u16()? {
        let (cx, sy, cz) = (r.i32()?, i32::from(r.u8()? as i8), r.i32()?);
        for _ in 0..r.u16()? {
            let (i, st) = (i32::from(r.u16()?), r.u16()?);
            let at = [
                cx * 16 + (i & 15),
                sy * 16 + (i >> 8),
                cz * 16 + ((i >> 4) & 15),
            ];
            out.push((at, st));
        }
    }
    Ok(out)
}

/// `TILES`: block entities that changed (json, see `docs/protocol.md`); `None`: gone.
pub fn write_tiles(w: &mut Writer, tiles: &[(Pos, Option<Vec<u8>>)]) {
    write_list(w, s::TILES, tiles, |w, (pos, json)| {
        let json = json.as_deref().unwrap_or_default();
        write_pos(w, *pos);
        w.u32(json.len() as u32).bytes(json);
    });
}

/// The tiles in the payload of a `TILES`.
#[allow(clippy::type_complexity)]
pub fn read_tiles(r: &mut Reader<'_>) -> Result<Vec<(Pos, Option<Vec<u8>>)>, Truncated> {
    read_list(r, |r| {
        let (pos, n) = (read_pos(r)?, r.u32()? as usize);
        let json = r.take(n)?;
        Ok((pos, (n > 0).then(|| json.to_vec())))
    })
}

/// `CRACKS2`: every block being broken now, with its stage 0..=9.
pub fn write_cracks(w: &mut Writer, list: &[(Pos, u8)]) {
    write_all_marks(w, s::CRACKS2, list);
}

/// `LIDS`: how many players look into a chest, ender chest or shulker box (its lid is open while
/// somebody does).
pub fn write_lids(w: &mut Writer, list: &[(Pos, u8)]) {
    write_list(w, s::LIDS, list, |w, &(pos, n)| {
        write_pos(w, pos);
        w.u8(n);
    });
}

/// A list that replaces the last one: also sent when it is empty, never split.
fn write_all_marks(w: &mut Writer, ty: u8, list: &[(Pos, u8)]) {
    let list = &list[..list.len().min(0xffff)];
    let at = w.begin(ty);
    w.u16(list.len() as u16);
    for &(pos, v) in list {
        write_pos(w, pos);
        w.u8(v);
    }
    w.end(at);
}

/// The payload of a `CRACKS2` or `LIDS`.
pub fn read_marks(r: &mut Reader<'_>) -> Result<Vec<(Pos, u8)>, Truncated> {
    read_list(r, |r| Ok((read_pos(r)?, r.u8()?)))
}

/// `BLOCKEVENT`: vanilla's block events (`a`, `b`) other than lids.
pub fn write_block_events(w: &mut Writer, list: &[(Pos, u8, u8)]) {
    write_list(w, s::BLOCKEVENT, list, |w, &(pos, a, b)| {
        write_pos(w, pos);
        w.u8(a).u8(b);
    });
}

/// The payload of a `BLOCKEVENT`.
pub fn read_block_events(r: &mut Reader<'_>) -> Result<Vec<(Pos, u8, u8)>, Truncated> {
    read_list(r, |r| Ok((read_pos(r)?, r.u8()?, r.u8()?)))
}

/// One entry of `PARTICLES2`: particles the server spreads.
#[derive(Debug, Clone, PartialEq)]
pub struct Particles {
    /// Without `minecraft:`, by its name in 1.13 and later.
    pub name: String,
    pub at: [f64; 3],
    pub spread: [f32; 3],
    pub speed: [f32; 3],
    /// 0: one, that flies `spread · speed`.
    pub count: u16,
    /// How place and speed are drawn: 0 both by the bell curve, 1 the place evenly between 0 and
    /// `spread` and the speed as it is, 2 the speed evenly too.
    pub even: u8,
    /// Colour, block, size, …; an empty object without any.
    pub data: serde_json::Value,
}

/// `PARTICLES2`.
pub fn write_particles(w: &mut Writer, list: &[Particles]) {
    write_list(w, s::PARTICLES2, list, |w, p| {
        w.str(&p.name);
        p.at.iter().for_each(|&v| {
            w.f64(v);
        });
        p.spread.iter().chain(&p.speed).for_each(|&v| {
            w.f32(v);
        });
        w.u16(p.count).u8(p.even);
        let json = match p.data.as_object() {
            Some(o) if !o.is_empty() => p.data.to_string(),
            _ => String::new(),
        };
        // (one that does not fit would be no json)
        let json = Some(json).filter(|j| j.len() <= 0xffff).unwrap_or_default();
        w.u16(json.len() as u16).bytes(json.as_bytes());
    });
}

/// The payload of a `PARTICLES2`.
pub fn read_particles(r: &mut Reader<'_>) -> Result<Vec<Particles>, Truncated> {
    read_list(r, |r| {
        let name = r.str()?;
        let at = [r.f64()?, r.f64()?, r.f64()?];
        let spread = [r.f32()?, r.f32()?, r.f32()?];
        let speed = [r.f32()?, r.f32()?, r.f32()?];
        let (count, even, n) = (r.u16()?, r.u8()?, usize::from(r.u16()?));
        let data = match r.take(n)? {
            [] => serde_json::json!({}),
            json => serde_json::from_slice(json).map_err(|_| Truncated)?,
        };
        Ok(Particles {
            name,
            at,
            spread,
            speed,
            count,
            even,
            data,
        })
    })
}

/// `WORLDEVENT`: the game's level events (position, number, data).
pub fn write_world_events(w: &mut Writer, list: &[(Pos, i32, i32)]) {
    write_list(w, s::WORLDEVENT, list, |w, &(pos, event, data)| {
        write_pos(w, pos);
        w.i32(event).i32(data);
    });
}

/// The payload of a `WORLDEVENT`.
pub fn read_world_events(r: &mut Reader<'_>) -> Result<Vec<(Pos, i32, i32)>, Truncated> {
    read_list(r, |r| Ok((read_pos(r)?, r.i32()?, r.i32()?)))
}

/// `BLAST`: an explosion.
#[derive(Debug, Clone, PartialEq)]
pub struct Blast {
    pub at: [f64; 3],
    pub radius: f32,
    /// The blocks it broke.
    pub blocks: u16,
    /// The large one it begins with, '' without.
    pub particle: String,
    /// The broken blocks seen from `at`, where the server says so (to 1.16.5).
    pub offsets: Vec<[i8; 3]>,
}

impl Blast {
    pub fn write(&self, w: &mut Writer) {
        let at = w.begin(s::BLAST);
        self.at.iter().for_each(|&v| {
            w.f64(v);
        });
        w.f32(self.radius).u16(self.blocks).str(&self.particle);
        let offsets = &self.offsets[..self.offsets.len().min(0xffff)];
        w.u16(offsets.len() as u16);
        for o in offsets {
            w.bytes(&o.map(|v| v as u8));
        }
        w.end(at);
    }

    pub fn read(r: &mut Reader<'_>) -> Result<Self, Truncated> {
        Ok(Blast {
            at: [r.f64()?, r.f64()?, r.f64()?],
            radius: r.f32()?,
            blocks: r.u16()?,
            particle: r.str()?,
            offsets: read_list(r, |r| {
                let b = r.take(3)?;
                Ok([b[0] as i8, b[1] as i8, b[2] as i8])
            })?,
        })
    }
}

/// `COLUMNS_DONE`: every column in view was sent, `columns` of them.
pub fn write_columns_done(w: &mut Writer, columns: usize) {
    let at = w.begin(s::COLUMNS_DONE);
    w.u16(columns.min(0xffff) as u16);
    w.end(at);
}
