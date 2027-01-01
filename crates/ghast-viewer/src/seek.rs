//! What a seek in a recording sends: the page's lasting state after a run of recorded frames, in
//! few bytes, for both wire revisions.

use std::collections::{BTreeMap, HashMap, HashSet};

use bytes::Bytes;
use serde_json::Value;

use crate::protocol::{Reader, SELF, Writer, s};
use crate::protocol2::{self as p2, Pos, s as s2};

/// Message types a seek drops (one-off effects that would all play at once).
fn seek_drop(ty: u8) -> bool {
    matches!(
        ty,
        s::HELLO
            | s::PARTICLES
            | s::EXPLOSION
            | s::LIGHTNING
            | s::EVENTS
            | s::COLLECT
            | s::REPLAY
            | s2::BLOCKEVENT
            | s2::PARTICLES2
            | s2::WORLDEVENT
            | s2::BLAST
    )
}

/// Messages of revision 2 that replace the last one of their type.
fn replaces(ty: u8) -> bool {
    matches!(
        ty,
        s2::STATUS | s2::TITLE | s2::ACTIONBAR | s2::CRACKS2 | s2::COLUMNS_DONE | s2::BORDER
    )
}

/// What changed in a column since its COLUMN.
#[derive(Default)]
struct Changes {
    blocks: BTreeMap<Pos, u16>,
    /// (A block that changes loses its tile: these are the ones told since.)
    tiles: BTreeMap<Pos, Option<Vec<u8>>>,
    biomes: Option<Bytes>,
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
///
/// Revision 2 the same way. Its patches (inventory, tab list …) become one patch per type, the
/// chat its last lines; these are not about the world and go out last, with what the bot itself
/// looks like and the mark that every column was sent.
pub struct SeekCompactor {
    out: Vec<Bytes>,
    /// Where in `out` the CHUNK or COLUMN of a column is.
    columns: HashMap<(i32, i32), usize>,
    // revision 2
    changes: BTreeMap<(i32, i32), Changes>,
    /// By column: who looks into its containers.
    lids: BTreeMap<(i32, i32), BTreeMap<Pos, u8>>,
    meta: BTreeMap<u32, Value>,
    equipment: BTreeMap<u32, Bytes>,
    /// The bot as an entity, which a RESET leaves alone: its META, EQUIP2 and ESTATE.
    own_meta: Option<Value>,
    own_equipment: Option<Bytes>,
    own_estate: Option<Bytes>,
    /// By type: the last one of those that replace each other.
    last: BTreeMap<u8, Bytes>,
    patches: BTreeMap<u8, Value>,
    /// The new lines, and whether they replace those the page has.
    chat: Option<(Vec<Value>, bool)>,
    /// The frames begin with the recording's first, and are of revision 2: panels they do not
    /// speak of are empty, whatever the page has of a later time.
    from_start: bool,
    rev2: bool,
    // both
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

pub(crate) fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
pub(crate) fn le_i32(b: &[u8], at: usize) -> i32 {
    le_u32(b, at) as i32
}

impl SeekCompactor {
    /// `page_empty`: the frames to come begin with the recording's first, and the page holds
    /// nothing of the world yet (a RESET went first).
    #[must_use]
    pub fn new(page_empty: bool) -> Self {
        SeekCompactor {
            out: Vec::new(),
            columns: HashMap::new(),
            changes: BTreeMap::new(),
            lids: BTreeMap::new(),
            meta: BTreeMap::new(),
            equipment: BTreeMap::new(),
            own_meta: None,
            own_equipment: None,
            own_estate: None,
            last: BTreeMap::new(),
            patches: BTreeMap::new(),
            chat: None,
            from_start: page_empty,
            rev2: false,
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
                s::CHUNK | s2::COLUMN | s::UNLOAD if len >= 8 => {
                    let k = (le_i32(frame, body), le_i32(frame, body + 4));
                    self.blocks.remove(&k);
                    self.changes.remove(&k);
                    if let Some(before) = self.columns.remove(&k) {
                        self.out[before] = Bytes::new();
                    }
                    if ty == s::UNLOAD {
                        self.lids.remove(&k);
                    } else {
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
                        self.meta.remove(&id);
                        self.equipment.remove(&id);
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
                // (a message that cannot be read says nothing to the page either)
                _ if self.add2(ty, &frame[body..end], &msg).is_none() => self.out.push(msg),
                _ => {}
            }
        }
    }

    /// A message of revision 2; `None` when there is nothing to compact.
    fn add2(&mut self, ty: u8, body: &[u8], msg: &Bytes) -> Option<()> {
        let column = |at: &Pos| (at[0] >> 4, at[2] >> 4);
        self.rev2 |= ty >= s2::WORLD;
        let mut r = Reader::new(body);
        match ty {
            s2::BLOCKS2 => {
                for (at, state) in p2::read_blocks(&mut r).unwrap_or_default() {
                    let c = self.changes.entry(column(&at)).or_default();
                    c.blocks.insert(at, state);
                    c.tiles.remove(&at);
                }
            }
            s2::TILES => {
                for (at, tile) in p2::read_tiles(&mut r).unwrap_or_default() {
                    let c = self.changes.entry(column(&at)).or_default();
                    c.tiles.insert(at, tile);
                }
            }
            s2::BIOMES if body.len() >= 8 => {
                let c = self.changes.entry((le_i32(body, 0), le_i32(body, 4)));
                c.or_default().biomes = Some(msg.clone());
            }
            s2::LIDS => {
                for (at, viewers) in p2::read_marks(&mut r).unwrap_or_default() {
                    self.lids
                        .entry(column(&at))
                        .or_default()
                        .insert(at, viewers);
                }
            }
            s2::SPAWN2 if body.len() >= 4 => {
                // a new entity under the id: nothing of the old one stays
                let id = le_u32(body, 0);
                if let Some(before) = self.spawned.remove(&id) {
                    self.out[before] = Bytes::new();
                }
                for j in self.extras.remove(&id).unwrap_or_default() {
                    self.out[j] = Bytes::new();
                }
                self.moves.remove(&id);
                self.meta.remove(&id);
                self.equipment.remove(&id);
                if self.removed_set.remove(&id) {
                    self.removed.retain(|r| *r != id);
                }
                self.spawned.insert(id, self.out.len());
                self.out.push(msg.clone());
            }
            s2::META => {
                if let Ok((id, patch)) = p2::read_entity_json(&mut r) {
                    let had = if id == SELF {
                        self.own_meta.get_or_insert_with(|| serde_json::json!({}))
                    } else {
                        self.meta.entry(id).or_insert_with(|| serde_json::json!({}))
                    };
                    p2::compose(had, patch, &[]);
                }
            }
            s2::EQUIP2 if body.len() >= 4 => {
                let id = le_u32(body, 0);
                if id == SELF {
                    self.own_equipment = Some(msg.clone());
                } else {
                    self.equipment.insert(id, msg.clone());
                }
            }
            // (the bot's comes alone; the message may get longer)
            s::ESTATE if body.len() >= 11 && body[..2] == [1, 0] && le_u32(body, 2) == SELF => {
                self.own_estate = Some(msg.clone());
            }
            s2::CHAT => {
                let m: Value = serde_json::from_slice(body).unwrap_or_default();
                let (lines, clear) = self.chat.get_or_insert_default();
                *clear |= m["clear"] == true;
                p2::merge_chat(lines, m);
            }
            _ if replaces(ty) => {
                self.last.insert(ty, msg.clone());
            }
            _ => {
                let tables = p2::tables(ty)?;
                if let Ok(patch) = serde_json::from_slice(body) {
                    match self.patches.entry(ty) {
                        std::collections::btree_map::Entry::Vacant(e) => {
                            e.insert(patch);
                        }
                        std::collections::btree_map::Entry::Occupied(mut e) => {
                            p2::compose(e.get_mut(), patch, tables);
                        }
                    }
                }
            }
        }
        Some(())
    }

    /// The messages so far (POSE and TIME still on the recording's clock); empties the
    /// compactor.
    pub fn take(&mut self) -> Vec<Bytes> {
        self.flush();
        self.columns.clear();
        if self.from_start && self.rev2 {
            for ty in p2::PATCHES {
                let mut all = match ty {
                    s2::WINDOW => Value::Null,
                    _ => serde_json::json!({"clear": true}),
                };
                if let Some(p) = self.patches.remove(&ty) {
                    p2::compose(&mut all, p, p2::tables(ty).unwrap_or_default());
                }
                self.patches.insert(ty, all);
            }
            self.chat.get_or_insert_default().1 = true;
            for ty in [s2::TITLE, s2::ACTIONBAR] {
                self.last.entry(ty).or_insert_with(|| {
                    let mut w = Writer::default();
                    w.json(ty, &Value::Null);
                    Bytes::from(w.into_vec())
                });
            }
        }
        let mut w = Writer::with_capacity(1024);
        if self.from_start && self.rev2 {
            // (as a page that comes has it)
            let mut meta = serde_json::json!({"clear": true});
            if let Some(m) = self.own_meta.take() {
                p2::compose(&mut meta, m, &[]);
            }
            self.own_meta = Some(meta);
            if self.own_equipment.is_none() {
                p2::write_entity_json(&mut w, s2::EQUIP2, SELF, &serde_json::json!({}));
            }
            if self.own_estate.is_none() {
                let at = w.begin(s::ESTATE);
                w.u16(1).u32(SELF).u8(0).u32(0);
                w.end(at);
            }
        }
        if let Some(m) = self.own_meta.take() {
            p2::write_entity_json(&mut w, s2::META, SELF, &m);
        }
        for m in [self.own_equipment.take(), self.own_estate.take()] {
            w.bytes(&m.unwrap_or_default());
        }
        for (ty, patch) in std::mem::take(&mut self.patches) {
            w.json(ty, &patch);
        }
        if let Some((lines, clear)) = self.chat.take() {
            let mut m = serde_json::json!({ "lines": lines });
            if clear {
                m["clear"] = true.into();
            }
            w.json(s2::CHAT, &m);
        }
        // (COLUMNS_DONE comes after all that is in columns; only BORDER has a higher id)
        for m in std::mem::take(&mut self.last).into_values() {
            w.bytes(&m);
        }
        self.out.push(Bytes::from(w.into_vec()));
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
                        | s::CRACKS
                        | s2::WORLD
                        | s2::COLUMN
                        | s2::BLOCKS2
                        | s2::TILES
                        | s2::BIOMES
                        | s2::LIDS
                        | s2::SPAWN2
                        | s2::META
                        | s2::EQUIP2)
                )
            )
        });
        self.columns.clear();
        self.blocks.clear();
        self.moves.clear();
        self.removed.clear();
        self.changes.clear();
        self.lids.clear();
        self.meta.clear();
        self.equipment.clear();
        self.last.remove(&s2::CRACKS2);
        self.last.remove(&s2::COLUMNS_DONE);
        self.last.remove(&s2::BORDER);
        self.patches.remove(&s2::DRAW);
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
        let changes = std::mem::take(&mut self.changes);
        let mut blocks: Vec<(Pos, u16)> = Vec::new();
        let mut tiles = Vec::new();
        for c in changes.into_values() {
            blocks.extend(c.blocks);
            tiles.extend(c.tiles);
            // (in any order with the rest: nothing else is about biomes)
            w.bytes(&c.biomes.unwrap_or_default());
        }
        p2::write_blocks(&mut w, &blocks);
        p2::write_tiles(&mut w, &tiles);
        let lids = std::mem::take(&mut self.lids);
        let lids: Vec<(Pos, u8)> = lids.into_values().flatten().collect();
        p2::write_lids(&mut w, &lids);
        for (id, meta) in std::mem::take(&mut self.meta) {
            p2::write_entity_json(&mut w, s2::META, id, &meta);
        }
        for m in std::mem::take(&mut self.equipment).into_values() {
            w.bytes(&m);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::messages;
    use serde_json::json;

    fn msg(ty: u8, f: impl FnOnce(&mut Writer)) -> Vec<u8> {
        let mut w = Writer::default();
        let at = w.begin(ty);
        f(&mut w);
        w.end(at);
        w.into_vec()
    }

    /// Messages of a later release, with more at their end, are kept whole.
    #[test]
    fn longer_messages_are_kept_whole() {
        let estate = |flags: u8| {
            msg(s::ESTATE, |w| {
                w.u16(1).u32(SELF).u8(flags).u32(0).bytes(&[9; 5]);
            })
        };
        let status = |health: f32| {
            msg(s2::STATUS, |w| {
                w.f32(health).bytes(&[7; 60]);
            })
        };
        let mut c = SeekCompactor::new(true);
        for part in [
            msg(s::RESET, |_| {}),
            msg(s2::WORLD, |w| {
                w.bytes(b"{}");
            }),
            estate(1),
            status(20.0),
            estate(8),
            status(5.0),
        ] {
            c.add(&Bytes::from(part));
        }
        let sent = c.take().concat();
        let of = |ty: u8| -> Vec<Vec<u8>> {
            let all = messages(&sent).map(Result::unwrap);
            all.filter(|m| m.ty == ty).map(|m| m.raw.to_vec()).collect()
        };
        assert_eq!(of(s::ESTATE), [estate(8)]);
        assert_eq!(of(s2::STATUS), [status(5.0)]);
    }

    /// What the bot's program drew is state, but of the world: a RESET takes it away.
    #[test]
    fn layers_are_state_of_the_world() {
        use serde_json::json;
        let draw = |j: Value| {
            Bytes::from(msg(s2::DRAW, |w| {
                w.bytes(j.to_string().as_bytes());
            }))
        };
        let reset = || Bytes::from(msg(s::RESET, |_| {}));
        let sent = |from_start: bool, frames: &[Bytes]| -> Vec<Value> {
            let mut c = SeekCompactor::new(from_start);
            frames.iter().for_each(|f| c.add(f));
            let sent = c.take().concat();
            let all = messages(&sent).map(Result::unwrap);
            let resets = |m: &crate::protocol::Message<'_>| m.ty == s::RESET;
            // (nothing drawn before the last RESET, and it is not before one)
            let mut out = Vec::new();
            for m in all {
                if resets(&m) {
                    assert_eq!(out, [json!(null); 0]);
                } else if m.ty == s2::DRAW {
                    out.push(serde_json::from_slice(m.body).unwrap());
                }
            }
            out
        };
        let first = draw(json!({"clear": true, "layers": {"a": {"done": 1}, "b": {}}}));
        let then = draw(json!({"layers": {"a": {"done": 2}, "b": null}}));
        let all = json!({"clear": true, "layers": {"a": {"done": 2}, "b": null}});
        let frames = [reset(), first.clone(), then.clone()];
        assert_eq!(sent(true, &frames), [all]);
        // on from where the page is: `b` goes there, too
        let gone = json!({"layers": {"a": {"done": 2}, "b": null}});
        assert_eq!(sent(false, &frames[2..]), [gone]);
        // into the next world
        let next = [first.clone(), then.clone(), reset()];
        assert_eq!(sent(false, &next), [json!(null); 0]);
        let next = [then, reset(), first.clone()];
        let told: Value = serde_json::from_slice(&first[5..]).unwrap();
        assert_eq!(sent(false, &next), [told]);
        assert_eq!(sent(true, &[reset()]), [json!(null); 0]);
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

    // ---- revision 2 ----------------------------------------------------------------------------

    /// A column's body, what changed since, and its new biomes.
    #[derive(Debug, Clone, Default, PartialEq)]
    struct Column2 {
        body: Vec<u8>,
        blocks: BTreeMap<Pos, u16>,
        /// `None`: lost with its block, or told to be gone.
        tiles: BTreeMap<Pos, Option<Vec<u8>>>,
        biomes: Vec<u8>,
    }

    #[derive(Debug, Clone, PartialEq)]
    struct Being2 {
        spawn: Vec<u8>,
        meta: Value,
        /// The last MOVES entry, ESTATE entry, SKIN, EQUIP2.
        last: BTreeMap<u8, Vec<u8>>,
    }

    /// The lasting state of a page of revision 2, as docs/protocol.md has it.
    #[derive(Debug, Clone, Default, PartialEq)]
    struct World2 {
        columns: BTreeMap<(i32, i32), Column2>,
        lids: BTreeMap<Pos, u8>,
        entities: BTreeMap<u32, Being2>,
        /// The bot's META, EQUIP2 and ESTATE.
        own: (Value, Vec<u8>, Vec<u8>),
        /// WORLD, CRACKS2, COLUMNS_DONE and BORDER.
        of_world: BTreeMap<u8, Vec<u8>>,
        panels: BTreeMap<u8, Value>,
        chat: Vec<Value>,
        last: BTreeMap<u8, Vec<u8>>,
    }

    impl World2 {
        fn play(&mut self, frame: &[u8]) {
            for m in messages(frame).map(Result::unwrap) {
                let b = m.body;
                let mut r = Reader::new(b);
                let items = |n: usize| b[2..].chunks_exact(n);
                let at = |p: &Pos| (p[0] >> 4, p[2] >> 4);
                match m.ty {
                    s::RESET => {
                        let old = std::mem::take(self);
                        self.panels = old.panels;
                        self.chat = old.chat;
                        self.last = old.last;
                        self.own = old.own;
                    }
                    s2::WORLD | s2::CRACKS2 | s2::COLUMNS_DONE | s2::BORDER => {
                        self.of_world.insert(m.ty, b.to_vec());
                    }
                    s2::COLUMN => {
                        let c = Column2 {
                            body: b.to_vec(),
                            ..Column2::default()
                        };
                        self.columns.insert((le_i32(b, 0), le_i32(b, 4)), c);
                    }
                    s::UNLOAD => {
                        let k = (le_i32(b, 0), le_i32(b, 4));
                        self.columns.remove(&k);
                        self.lids.retain(|p, _| at(p) != k);
                    }
                    s2::BLOCKS2 => {
                        for (p, st) in p2::read_blocks(&mut r).unwrap() {
                            if let Some(c) = self.columns.get_mut(&at(&p)) {
                                c.blocks.insert(p, st);
                                c.tiles.insert(p, None);
                            }
                        }
                    }
                    s2::TILES => {
                        for (p, tile) in p2::read_tiles(&mut r).unwrap() {
                            if let Some(c) = self.columns.get_mut(&at(&p)) {
                                c.tiles.insert(p, tile);
                            }
                        }
                    }
                    s2::BIOMES => {
                        if let Some(c) = self.columns.get_mut(&(le_i32(b, 0), le_i32(b, 4))) {
                            c.biomes = b.to_vec();
                        }
                    }
                    s2::LIDS => {
                        for (p, n) in p2::read_marks(&mut r).unwrap() {
                            self.lids.insert(p, n);
                            self.lids.retain(|_, n| *n > 0);
                        }
                    }
                    s2::SPAWN2 => {
                        let e = Being2 {
                            spawn: b.to_vec(),
                            meta: json!({}),
                            last: BTreeMap::new(),
                        };
                        self.entities.insert(le_u32(b, 0), e);
                    }
                    s2::META => {
                        let (id, patch) = p2::read_entity_json(&mut r).unwrap();
                        if id == SELF {
                            p2::merge(&mut self.own.0, patch, &[]);
                        } else if let Some(e) = self.entities.get_mut(&id) {
                            p2::merge(&mut e.meta, patch, &[]);
                        }
                    }
                    s2::EQUIP2 if le_u32(b, 0) == SELF => self.own.1 = b.to_vec(),
                    s::ESTATE if le_u32(b, 2) == SELF => self.own.2 = b.to_vec(),
                    s::MOVES | s::ESTATE => {
                        for i in items(if m.ty == s::MOVES { MOVE_BYTES } else { 9 }) {
                            if let Some(e) = self.entities.get_mut(&le_u32(i, 0)) {
                                e.last.insert(m.ty, i.to_vec());
                            }
                        }
                    }
                    s::SKIN | s2::EQUIP2 => {
                        if let Some(e) = self.entities.get_mut(&le_u32(b, 0)) {
                            e.last.insert(m.ty, b.to_vec());
                        }
                    }
                    s::REMOVE => {
                        for i in items(4) {
                            self.entities.remove(&le_u32(i, 0));
                        }
                    }
                    s2::CHAT => {
                        p2::merge_chat(&mut self.chat, serde_json::from_slice(b).unwrap());
                    }
                    s2::BLOCKEVENT | s2::PARTICLES2 | s2::WORLDEVENT | s2::BLAST => {}
                    ty if p2::PATCHES.contains(&ty) => {
                        let state = self.panels.entry(ty).or_default();
                        let patch = serde_json::from_slice(b).unwrap();
                        p2::merge(state, patch, p2::tables(ty).unwrap());
                    }
                    ty => {
                        self.last.insert(ty, b.to_vec());
                    }
                }
            }
        }

        /// What cannot be told apart on the page: a panel nobody spoke of and an empty one, a
        /// title that never was and one that is gone, a bot without clothes and flags.
        fn seen(mut self) -> Self {
            if self.own.0.is_null() {
                self.own.0 = json!({});
            }
            for (had, none) in [
                (&mut self.own.1, own_message(s2::EQUIP2, 0)),
                (&mut self.own.2, own_message(s::ESTATE, 0)),
            ] {
                if had.is_empty() {
                    *had = none[5..].to_vec();
                }
            }
            self.panels
                .retain(|_, v| v.as_object().is_some_and(|o| !o.is_empty()));
            self.last.retain(|_, b| b != b"null");
            self
        }
    }

    /// The bot's EQUIP2 or ESTATE number `i` (0: nothing on, no flags).
    fn own_message(ty: u8, i: u16) -> Vec<u8> {
        let mut w = Writer::default();
        if ty == s::ESTATE {
            return msg(ty, |w| {
                w.u16(1).u32(SELF).u8(i as u8).u32(0);
            });
        }
        let worn = if i == 0 {
            json!({})
        } else {
            json!({"head": {"id": i}})
        };
        p2::write_entity_json(&mut w, ty, SELF, &worn);
        w.into_vec()
    }

    /// Made-up sessions of revision 2.
    fn sessions2(seed: u64, frames: u16) -> Vec<Bytes> {
        let mut rng = seed;
        let mut roll = move |n: u64| {
            rng = rng
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (rng >> 33) % n
        };
        let mut known = HashSet::new();
        let mut window = p2::Panel::new(s2::WINDOW);
        let mut bag = p2::Panel::new(s2::INVENTORY2);
        let state = |i: u16| {
            msg(s::STATE, |w| {
                w.bytes(format!(r#"{{"inGame":true,"n":{i}}}"#).as_bytes());
            })
        };
        let mut out = vec![[state(0), msg(s::WEATHER, |_| {}), msg(s2::STATUS, |_| {})].concat()];
        for i in 1..frames {
            let id = roll(5) as u32;
            let (cx, cz) = (roll(3) as i32 - 1, roll(2) as i32);
            let at = [cx * 16 + roll(2) as i32, -60, cz * 16];
            let mut w = Writer::default();
            let spawn = |w: &mut Writer, known: &mut HashSet<u32>| {
                known.insert(id);
                w.bytes(&msg(s2::SPAWN2, |w| {
                    w.u32(id).u16(i);
                }));
            };
            let being = known.contains(&id);
            let small = |ty: u8| {
                msg(ty, |w| {
                    w.u16(i);
                })
            };
            match roll(48) {
                0 => {
                    known.clear();
                    w.bytes(&msg(s::RESET, |_| {}));
                    w.bytes(&small(s2::WORLD));
                }
                1 => {
                    w.bytes(&state(i));
                }
                2..=8 => p2::write_packed(&mut w, s2::COLUMN, (cx, cz), &i.to_le_bytes()),
                9 | 10 => {
                    w.bytes(&msg(s::UNLOAD, |w| {
                        w.i32(cx).i32(cz);
                    }));
                }
                11..=15 => {
                    p2::write_block_events(&mut w, &[(at, 0, 1)]);
                    p2::write_blocks(&mut w, &[(at, i)]);
                    if roll(3) == 0 {
                        p2::write_tiles(&mut w, &[(at, Some(vec![b'1'; 1]))]);
                    }
                }
                16..=18 => {
                    let tile = (roll(3) > 0).then(|| i.to_string().into_bytes());
                    p2::write_tiles(&mut w, &[(at, tile)]);
                }
                19 => p2::write_packed(&mut w, s2::BIOMES, (cx, cz), &i.to_le_bytes()),
                20..=23 => spawn(&mut w, &mut known),
                24 | 25 if being => {
                    known.remove(&id);
                    w.bytes(&msg(s::REMOVE, |w| {
                        w.u16(1).u32(id);
                    }));
                    // the id's next entity, within the tick
                    if roll(2) == 0 {
                        spawn(&mut w, &mut known);
                    }
                }
                26 | 27 if being => {
                    w.bytes(&msg(s::MOVES, |w| {
                        w.u16(1).u32(id).bytes(&[i as u8; MOVE_BYTES - 4]);
                    }));
                }
                28 | 29 if being => {
                    let field = ["baby", "pose"][roll(2) as usize];
                    let value = [json!(i), Value::Null][roll(2) as usize].clone();
                    p2::write_entity_json(&mut w, s2::META, id, &json!({ field: value }));
                }
                30 if being => {
                    p2::write_entity_json(&mut w, s2::EQUIP2, id, &json!({"main": {"id": i}}));
                }
                31 if being => {
                    w.bytes(&msg(s::SKIN, |w| {
                        w.u32(id).u16(i);
                    }));
                }
                32 | 33 if being => {
                    w.bytes(&msg(s::ESTATE, |w| {
                        w.u16(1).u32(id).u8(1).u32(u32::from(i));
                    }));
                }
                34 | 35 => p2::write_lids(&mut w, &[(at, roll(3) as u8)]),
                36 => {
                    w.bytes(&small(s2::CRACKS2));
                }
                37 => {
                    let ty = [s2::COLUMNS_DONE, s2::BORDER][roll(2) as usize];
                    w.bytes(&small(ty));
                }
                38 | 39 => {
                    let slot = roll(3).to_string();
                    let slots = json!({ slot: {"id": i}, "9": {"id": roll(2)} });
                    bag.set(&mut w, json!({"held": roll(2), "slots": slots}));
                    if roll(10) == 0 {
                        // (a new session)
                        bag.forget();
                    }
                }
                40 | 41 => {
                    let open = json!({"id": roll(2), "props": {roll(3).to_string(): i}});
                    let closed = roll(3) == 0;
                    window.set(&mut w, if closed { Value::Null } else { open });
                }
                42 | 43 => {
                    let mut lines = json!({"lines": (0..roll(40)).collect::<Vec<_>>()});
                    if roll(5) == 0 {
                        lines["clear"] = true.into();
                    }
                    w.json(s2::CHAT, &lines);
                }
                44 => {
                    let title = [json!({"at": i}), Value::Null][roll(2) as usize].clone();
                    w.json(s2::TITLE, &title);
                }
                45 => {
                    w.bytes(&small(s2::STATUS));
                    p2::write_world_events(&mut w, &[(at, 2000, 1)]);
                }
                46 => match roll(4) {
                    0 => {
                        w.bytes(&own_message(s2::EQUIP2, i));
                    }
                    1 => {
                        w.bytes(&own_message(s::ESTATE, i));
                    }
                    n => {
                        // (the first one of a session begins anew)
                        let pose = if n == 2 { json!(i) } else { Value::Null };
                        let mut patch = json!({ "pose": pose });
                        if roll(4) == 0 {
                            patch["clear"] = true.into();
                        }
                        p2::write_entity_json(&mut w, s2::META, SELF, &patch);
                    }
                },
                _ => {
                    w.bytes(&small(s::WEATHER));
                }
            }
            out.push(w.into_vec());
        }
        out.into_iter().map(Bytes::from).collect()
    }

    /// The same for revision 2: ahead from any place, and back to any place from the end.
    #[test]
    fn a_seek_is_the_full_playback_2() {
        let play = |frames: &[Bytes]| {
            let mut w = World2::default();
            frames.iter().for_each(|f| w.play(f));
            w
        };
        for seed in 0..400 {
            let frames = sessions2(seed, 300);
            let to = 1 + seed as usize % 299;
            for from in [0, to / 2] {
                let mut c = SeekCompactor::new(from == 0);
                frames[from..to].iter().for_each(|f| c.add(f));
                let sent = c.take().concat();
                let played = play(&frames[..to]);
                let mut sought = if from == 0 {
                    // back, from the end of the recording
                    let mut w = play(&frames);
                    w.play(&msg(s::RESET, |_| {}));
                    w
                } else {
                    play(&frames[..from])
                };
                sought.play(&sent);
                assert_eq!(
                    sought.seen(),
                    played.clone().seen(),
                    "seed {seed} from {from} to {to}"
                );
                let columns = messages(&sent).map(Result::unwrap);
                let columns: Vec<_> = columns.filter(|m| m.ty == s2::COLUMN).collect();
                for m in &columns {
                    let k = (le_i32(m.body, 0), le_i32(m.body, 4));
                    let live = played.columns.get(&k).map(|c| &c.body[..]);
                    assert_eq!(live, Some(m.body), "seed {seed} from {from}: old {k:?}");
                }
                let kinds: Vec<u8> = messages(&sent).map(|m| m.unwrap().ty).collect();
                assert!(!kinds.contains(&s2::BLOCKEVENT) && !kinds.contains(&s2::WORLDEVENT));
                for ty in [
                    s2::STATUS,
                    s2::INVENTORY2,
                    s2::CHAT,
                    s2::COLUMNS_DONE,
                    s2::BORDER,
                ] {
                    let n = kinds.iter().filter(|t| **t == ty).count();
                    assert!(n <= 1, "seed {seed}: {n} of {ty}");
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
