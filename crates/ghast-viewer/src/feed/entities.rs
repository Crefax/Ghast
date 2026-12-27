//! Entities: what the page was told about each of them, their spawns, moves, looks and skins.

use std::collections::HashMap;

use bytes::Bytes;
use ghast_client::teams::Teams;
use ghast_entity::{
    EQUIPMENT_SLOTS, Entities, Entity, EntityClass, EntityType, Item, Metadata, PlayerInfo,
};

use super::beings::{Being, Finery, Reader};
use super::{BotView, Feed, Notice};
use crate::entities::{
    display_name_in, estate_flags_in, kind_of, looks_of_in, name_of_in, object_info, pitch_rad,
    size_of_entity_in, stack_of_in, variant_of_in, yaw_rad,
};
use crate::protocol::{Looks, SELF, Writer, s, skin_flag, write_looks};
use crate::skins::{Textures, slim_by_uuid};

/// What the page was told about an entity, and what it was derived from.
#[derive(Debug, Clone)]
pub(super) struct Known {
    seen: u64,
    pub(super) pos: [f64; 3],
    pub(super) rot: [f32; 3],
    estate: u64,
    meta: Metadata,
    equip: [Option<Item>; EQUIPMENT_SLOTS],
    vehicle: Option<i32>,
    leash: Option<i32>,
    /// The bed a packet of its own put it in.
    bed: Option<[i32; 3]>,
    skin: Option<String>,
    pub(super) kind: u8,
    pub(super) size: (f32, f32),
    player: bool,
    ty: EntityType,
    pub(super) uuid: u128,
    /// Revision 2: the rest of what the page was told.
    being: Option<Box<Being>>,
    finery: Finery,
    // revision 1: the SPAWN message (rewritten with the last position for a snapshot)
    item: (u16, u16),
    variant: u16,
    looks: Option<Looks>,
    name: String,
    label: String,
    /// 26.1: the `ENTITY` text message.
    text: Option<Vec<u8>>,
}

impl Known {
    /// An entity that appeared, without what only one revision says.
    fn new(e: &Entity, stamp: u64, pos: [f64; 3]) -> Self {
        Known {
            seen: stamp,
            pos,
            rot: [e.yaw(), e.pitch(), e.head_yaw()],
            estate: 0,
            meta: e.metadata().clone(),
            equip: std::array::from_fn(|i| e.equipment(i).cloned()),
            vehicle: e.vehicle(),
            leash: e.leash_holder(),
            bed: None,
            skin: None,
            kind: kind_of(e),
            size: (0.0, 0.0),
            player: e.class() == EntityClass::Player,
            ty: e.entity_type(),
            uuid: e.uuid().as_u128(),
            being: None,
            finery: Finery::default(),
            item: (0, 0),
            variant: 0,
            looks: None,
            name: String::new(),
            label: String::new(),
            text: None,
        }
    }
}

/// What the tab list says of a player, or said last. Like the client the feed keeps it for as long
/// as the player is there: servers take the entry of an NPC away again once it was spawned.
#[derive(Debug, Clone)]
pub(super) struct Person {
    pub(super) name: Box<str>,
    /// The `textures` property (to see changes) and its parse.
    pub(super) raw: Option<Box<str>>,
    pub(super) textures: Textures,
    /// The last look ([`Feed::look_around`]) that saw the player.
    seen: u64,
}

/// By UUID.
pub(super) type People = HashMap<u128, Person>;

/// Every so many ticks the skins of the players around are looked for again, without a reason: a
/// download that failed may be tried again some time, and what is shown counts as used.
const SKIN_TICKS: u64 = 20;
/// The same for heads and items, when a download failed.
const RETRY_TICKS: u64 = 200;

impl Feed {
    pub(super) fn entities(&mut self, v: &dyn BotView) {
        // a skin came that an item shows
        let again = std::mem::take(&mut self.items_again);
        let Some(ents) = v.entities() else {
            return;
        };
        let stamp = self.ticks;
        let me = v.entity_id();
        let lo = f64::from(self.lo);
        let tab = Some(ents.players_revision());
        let tab_changed = self.tab_seen != tab;
        self.tab_seen = tab;
        for e in ents.iter() {
            if e.id() == me {
                continue;
            }
            let id = e.id();
            let mut respawn = false;
            match self.known.get_mut(&id) {
                Some(k) if k.ty == e.entity_type() && k.uuid == e.uuid().as_u128() => {
                    k.seen = stamp;
                    let p = e.position();
                    let p = [p[0], p[1] - lo, p[2]];
                    let rot = [e.yaw(), e.pitch(), e.head_yaw()];
                    if p != k.pos || rot != k.rot {
                        k.pos = p;
                        k.rot = rot;
                        self.moved.push(id);
                    }
                    let equip_changed =
                        (0..EQUIPMENT_SLOTS).any(|i| e.equipment(i) != k.equip[i].as_ref());
                    let meta_changed = e.metadata() != &k.meta;
                    if let (Some(being), Some(version)) = (&mut k.being, self.version) {
                        let equip_changed = k.finery.changed(e) || equip_changed;
                        let bed = self.sleeping.get(&id).copied();
                        let links = (e.leash_holder(), e.vehicle(), bed);
                        let moved_seat = links != (k.leash, k.vehicle, k.bed)
                            // (the tab list came after it)
                            || (k.player && being.nameless() && ents.player_name(id).is_some());
                        if meta_changed || moved_seat || equip_changed || again {
                            let mut reader = Reader {
                                version,
                                me,
                                view: v,
                                skins: &self.skins,
                                proxy: self.skin_proxy.as_ref(),
                                waits: &mut self.item_waits,
                            };
                            let meta = (meta_changed || moved_seat || again)
                                .then(|| reader.meta(e, ents, bed));
                            let worn = (equip_changed || again).then(|| reader.worn(e));
                            being.update(&mut self.reliable, id as u32, meta, worn);
                            (k.leash, k.bed) = (links.0, bed);
                        }
                    }
                    if equip_changed || meta_changed {
                        k.meta = e.metadata().clone();
                        for (i, slot) in k.equip.iter_mut().enumerate() {
                            *slot = e.equipment(i).cloned();
                        }
                        let variant = if k.being.is_none() {
                            variant_of_in(e, self.map)
                        } else {
                            0
                        };
                        if k.being.is_some() {
                            // (said above)
                        } else if variant != k.variant {
                            // a new variant (slime size, sheared sheep …): spawn it again
                            respawn = true;
                        } else {
                            let looks = looks_of_in(e, self.map);
                            if looks != k.looks {
                                write_looks(
                                    &mut self.reliable,
                                    id as u32,
                                    looks.as_ref().unwrap_or(&Looks::default()),
                                );
                                k.looks = looks;
                            }
                            let st = stack_of_in(e, self.map);
                            if st != k.item {
                                k.item = st;
                                let at = self.reliable.begin(s::EQUIP);
                                self.reliable.u32(id as u32).u16(st.0).u16(st.1);
                                self.reliable.end(at);
                            }
                            if self.modern {
                                let text = self.map.and_then(|m| (m.entity_text)(e)).map(|j| {
                                    let mut w = Writer::with_capacity(128);
                                    w.json(s::ENTITY, &j);
                                    w.into_vec()
                                });
                                if text != k.text {
                                    if let Some(t) = &text {
                                        self.reliable.bytes(t);
                                    }
                                    k.text = text;
                                }
                            }
                        }
                        self.estate_dirty.insert(id);
                    }
                    if e.vehicle() != k.vehicle {
                        k.vehicle = e.vehicle();
                        self.estate_dirty.insert(id);
                    }
                    // (not all of them in the same tick)
                    let due = (stamp + u64::from(id as u32)).is_multiple_of(SKIN_TICKS);
                    if k.player && (tab_changed || due) {
                        let uuid = k.uuid;
                        let info = ents.player_info(&e.uuid());
                        if info.is_some_and(|i| self.meet(uuid, i)) || due {
                            self.skin_again(id, uuid);
                        }
                    }
                }
                // The id's first entity, or (removed and spawned within the tick) its next one.
                other => {
                    if other.is_some() {
                        self.forget(&[id]);
                    }
                    self.spawn(e, v, ents, stamp);
                    self.estate_dirty.insert(id);
                }
            }
            if respawn {
                self.spawn(e, v, ents, stamp);
            }
        }
        let gone: Vec<i32> = self
            .known
            .iter()
            .filter(|(_, k)| k.seen != stamp)
            .map(|(id, _)| *id)
            .collect();
        if !gone.is_empty() {
            self.forget(&gone);
        }
    }

    /// Entities that are gone: tells the page and drops what is known about them.
    pub(super) fn forget(&mut self, gone: &[i32]) {
        let at = self.reliable.begin(s::REMOVE);
        self.reliable.u16(gone.len().min(0xffff) as u16);
        for id in gone.iter().take(0xffff) {
            self.reliable.u32(*id as u32);
        }
        self.reliable.end(at);
        for id in gone {
            if let Some(k) = self.known.remove(id).filter(|k| k.player)
                // (it may be back already, as another entity)
                && !self.known.values().any(|o| o.player && o.uuid == k.uuid)
            {
                self.people.remove(&k.uuid);
            }
            self.moved.retain(|m| m != id);
            self.estate_dirty.remove(id);
            self.sleeping.remove(id);
            self.skin_sent.remove(&(*id as u32));
        }
    }

    pub(super) fn spawn(&mut self, e: &Entity, v: &dyn BotView, ents: &Entities, stamp: u64) {
        let id = e.id();
        let mut k = Known::new(e, stamp, self.page_pos(e.position()));
        let player = k.player;
        if let Some(version) = self.version.filter(|_| self.rev2) {
            let mut reader = Reader {
                version,
                me: self.self_id,
                view: v,
                skins: &self.skins,
                proxy: self.skin_proxy.as_ref(),
                waits: &mut self.item_waits,
            };
            k.finery.changed(e);
            k.bed = self.sleeping.get(&id).copied();
            let mut being = reader.being(e, ents, k.bed);
            k.size = reader.size(e);
            if being.silent {
                write_lightning(&mut self.fx, k.pos);
            }
            if player
                && being.nameless()
                && let Some(p) = self.people.get(&k.uuid)
            {
                being.name(&p.name);
            }
            being.write(&mut self.reliable, id as u32, &k);
            k.being = Some(Box::new(being));
            // (teams and scores are told for players, and for the mobs in a team)
            let in_team = |t: &Teams| !t.is_empty() && t.team_of(&e.uuid().to_string()).is_some();
            if player || v.teams().is_some_and(in_team) {
                self.panels.crowd += 1;
            }
        } else {
            k.label = if player {
                (ents.player_info(&e.uuid()).map(|p| &p.name))
                    .or_else(|| self.people.get(&k.uuid).map(|p| &p.name))
                    .map(ToString::to_string)
                    .unwrap_or_default()
            } else if object_info(e).is_some() {
                String::new()
            } else {
                display_name_in(e, self.map).to_string()
            };
            k.looks = looks_of_in(e, self.map);
            k.item = stack_of_in(e, self.map);
            k.variant = variant_of_in(e, self.map);
            k.estate = self.known.get(&id).map_or(0, |k| k.estate);
            k.name = name_of_in(e, self.map);
            k.size = size_of_entity_in(e, self.map);
            k.text = self.entity_text(e);
            write_spawn(&mut self.reliable, id as u32, &k);
            if let Some(t) = &k.text {
                self.reliable.bytes(t);
            }
        }
        if player {
            if let Some(info) = ents.player_info(&e.uuid()) {
                self.meet(k.uuid, info);
            }
            let key = self.skin_key(k.uuid);
            self.write_skin(id as u32, &key);
            k.skin = Some(key);
        }
        self.known.insert(id, k);
    }

    /// 26.1: the `ENTITY` text message of an entity.
    pub(super) fn entity_text(&self, e: &Entity) -> Option<Vec<u8>> {
        if let Some(m) = self.map {
            let j = (m.entity_text)(e)?;
            let mut w = Writer::with_capacity(128);
            w.json(s::ENTITY, &j);
            return Some(w.into_vec());
        }
        let _ = e;
        None
    }

    /// An entity position on the page.
    pub(super) fn page_pos(&self, p: [f64; 3]) -> [f64; 3] {
        [p[0], p[1] - f64::from(self.lo), p[2]]
    }

    /// `flags|skin|cape` of a profile (the paths '' until downloaded; downloads are started).
    pub(super) fn skin_key(&mut self, uuid: u128) -> String {
        let textures = self.people.get(&uuid).map(|p| p.textures.clone());
        self.textures_key(textures.as_ref(), slim_by_uuid(uuid))
    }

    pub(super) fn textures_key(&mut self, t: Option<&Textures>, slim_default: bool) -> String {
        let slim = match t {
            Some(t) if t.skin.is_some() => t.slim,
            _ => slim_default,
        };
        let mut path = |url: Option<&String>, cape: bool| -> String {
            let Some(url) = url else { return String::new() };
            if let Some(p) = self.skins.ready(url) {
                return p;
            }
            if (self.skins).load_via(url, cape, self.skin_proxy.as_ref()) {
                self.skin_waits.insert(url.clone());
            }
            String::new()
        };
        let skin = path(t.and_then(|t| t.skin.as_ref()), false);
        let cape = path(t.and_then(|t| t.cape.as_ref()), true);
        format!("{}|{skin}|{cape}", if slim { skin_flag::SLIM } else { 0 })
    }

    /// `SKIN` of a player when it is another one now.
    fn skin_again(&mut self, id: i32, uuid: u128) {
        let key = self.skin_key(uuid);
        if let Some(k) = self.known.get_mut(&id)
            && k.skin.as_ref() != Some(&key)
        {
            k.skin = Some(key.clone());
            self.write_skin(id as u32, &key);
        }
    }

    pub(super) fn write_skin(&mut self, id: u32, key: &str) {
        self.skin_sent.insert(id, key.to_string());
        write_skin_msg(&mut self.reliable, id, key);
    }

    /// The tab list says `info` of a player; whether that is new.
    fn meet(&mut self, uuid: u128, info: &PlayerInfo) -> bool {
        if (self.people.get(&uuid)).is_some_and(|p| p.raw == info.textures && p.name == info.name) {
            return false;
        }
        let raw = info.textures.clone();
        let textures = raw.as_deref().and_then(crate::skins::parse_textures);
        let person = Person {
            name: info.name.clone(),
            raw,
            textures: textures.unwrap_or_default(),
            seen: self.looks,
        };
        self.people.insert(uuid, person);
        true
    }

    /// Notes who the players around are, and forgets who left.
    pub(super) fn look_around(&mut self, v: &dyn BotView) {
        let Some(ents) = v.entities() else { return };
        self.looks += 1;
        for e in ents.iter().filter(|e| e.class() == EntityClass::Player) {
            let uuid = e.uuid().as_u128();
            if let Some(info) = ents.player_info(&e.uuid()) {
                self.meet(uuid, info);
            }
            if let Some(p) = self.people.get_mut(&uuid) {
                p.seen = self.looks;
            }
        }
        let (looks, me) = (self.looks, self.me);
        (self.people).retain(|uuid, p| p.seen == looks || Some(*uuid) == me);
    }

    pub(super) fn skin_self(&mut self, ents: Option<&Entities>) {
        let mine = ents.and_then(|e| (e.players()).find(|(_, p)| *p.name == *self.cfg.account));
        if let Some((u, info)) = mine {
            let uuid = u.as_u128();
            self.me = Some(uuid);
            self.meet(uuid, info);
        }
        let key = match self.me {
            Some(uuid) => self.skin_key(uuid),
            None => self.textures_key(None, false),
        };
        if self.skin_sent.get(&SELF) != Some(&key) {
            self.write_skin(SELF, &key);
        }
    }

    /// Downloads that finished: SKIN again for the players using them, columns with skulls.
    pub(super) fn poll_skins(&mut self, ents: Option<&Entities>, notices: &mut Vec<Notice>) {
        if !self.skin_waits.is_empty() {
            let done: Vec<String> = self
                .skin_waits
                .iter()
                .filter(|u| !self.skins.loading(u))
                .cloned()
                .collect();
            if !done.is_empty() {
                for u in &done {
                    self.skin_waits.remove(u);
                }
                let players: Vec<(i32, u128)> = self
                    .known
                    .iter()
                    .filter(|(_, k)| k.player)
                    .map(|(id, k)| (*id, k.uuid))
                    .collect();
                for (id, uuid) in players {
                    self.skin_again(id, uuid);
                }
                self.skin_self(ents);
            }
        }
        if !self.item_waits.is_empty() {
            let skins = &self.skins;
            let done = self.item_waits.extract_if(|u| !skins.loading(u));
            for u in done {
                if skins.ready(&u).is_some() {
                    self.items_again = true;
                } else {
                    self.item_fails.insert(u);
                }
            }
        }
        if !self.tab_waits.is_empty() {
            let skins = &self.skins;
            let waiting = self.tab_waits.len();
            self.tab_waits.retain(|u| skins.loading(u));
            self.tab_again |= self.tab_waits.len() != waiting;
        }
        // the heads to be made again: their skin came, or it is time to ask for it again
        let mut again = Vec::new();
        if self.ticks.is_multiple_of(RETRY_TICKS) {
            let skins = &self.skins;
            if self.item_fails.iter().any(|u| skins.may_retry(u)) {
                self.item_fails.clear();
                self.items_again = true;
            }
            for (_, heads) in self.head_fails.extract_if(|u, _| skins.may_retry(u)) {
                again.extend(heads);
            }
        }
        if !self.head_waits.is_empty() {
            let skins = &self.skins;
            for (u, heads) in self.head_waits.extract_if(|u, _| !skins.loading(u)) {
                if skins.ready(&u).is_some() {
                    again.extend(heads);
                } else {
                    self.head_fails.entry(u).or_default().extend(heads);
                }
            }
        }
        for at in again {
            let k = (at[0] >> 4, at[2] >> 4);
            // (also out of view: the encoding is kept for when it comes back)
            self.stale(k.0, k.1);
            if self.rev2 {
                self.tiles_dirty.insert(at);
            } else if self.loaded.contains(&k) {
                notices.push(Notice::ColumnChanged(k.0, k.1));
            }
        }
    }

    fn estate_of(&mut self, e: &Entity, v: &dyn BotView) -> u64 {
        let asleep = self.sleeping.contains_key(&e.id());
        if let Some(version) = self.version.filter(|_| self.rev2) {
            let reader = Reader {
                version,
                me: self.self_id,
                view: v,
                skins: &self.skins,
                proxy: None,
                waits: &mut self.item_waits,
            };
            return reader.estate(e, asleep);
        }
        let flags = estate_flags_in(e, self.map, asleep);
        let vehicle = e.vehicle().map_or(0, |v| v as u32 + 1);
        u64::from(flags) | (u64::from(vehicle) << 8)
    }

    /// `ESTATE` of the entities whose flags or vehicle changed.
    pub(super) fn close_states(&mut self, v: &dyn BotView) {
        if self.estate_dirty.is_empty() {
            return;
        }
        let mut list = Vec::new();
        let dirty = std::mem::take(&mut self.estate_dirty);
        for id in dirty {
            let Some(e) = v.entities().and_then(|ents| ents.get(id)) else {
                continue;
            };
            let value = self.estate_of(e, v);
            if let Some(k) = self.known.get_mut(&id).filter(|k| k.estate != value) {
                k.estate = value;
                list.push((id as u32, value));
            }
        }
        if !list.is_empty() {
            write_states(&mut self.reliable, &list);
        }
    }

    /// Every known entity for a page that connects, and the bot's own skin.
    pub(super) fn snapshot_entities(&self, w: &mut Writer) {
        let mut states = Vec::new();
        for (id, k) in &self.known {
            let id = *id as u32;
            if let Some(being) = &k.being {
                being.write(w, id, k);
            } else {
                write_spawn(w, id, k);
                w.bytes(k.text.as_deref().unwrap_or_default());
            }
            if let Some(key) = &k.skin {
                write_skin_msg(w, id, key);
            }
            if k.estate != 0 {
                states.push((id, k.estate));
            }
        }
        if let Some(key) = self.skin_sent.get(&SELF) {
            write_skin_msg(w, SELF, key);
        }
        if !states.is_empty() {
            write_states(w, &states);
        }
        self.own.snapshot(w);
    }

    /// `MOVES` of every known entity (for a page that dropped volatile frames).
    #[must_use]
    pub fn all_moves(&self) -> Option<Bytes> {
        if !self.in_game || self.known.is_empty() {
            return None;
        }
        let mut w = Writer::with_capacity(16 + self.known.len() * 40);
        let at = w.begin(s::MOVES);
        let n = self.known.len().min(0xffff);
        w.u16(n as u16);
        for (id, k) in self.known.iter().take(n) {
            write_move(&mut w, *id as u32, k);
        }
        w.end(at);
        Some(Bytes::from(w.into_vec()))
    }
}

pub(super) fn write_spawn(w: &mut Writer, id: u32, k: &Known) {
    let at = w.begin(s::SPAWN);
    w.u32(id).u8(k.kind).str(&k.name).str(&k.label);
    w.f64(k.pos[0]).f64(k.pos[1]).f64(k.pos[2]);
    w.f32(yaw_rad(k.rot[0]))
        .f32(pitch_rad(k.rot[1]))
        .f32(yaw_rad(k.rot[2]));
    w.f32(k.size.0)
        .f32(k.size.1)
        .u16(k.item.0)
        .u16(k.item.1)
        .u16(k.variant);
    w.end(at);
    if let Some(l) = &k.looks {
        write_looks(w, id, l);
    }
}

pub(super) fn write_move(w: &mut Writer, id: u32, k: &Known) {
    w.u32(id).f64(k.pos[0]).f64(k.pos[1]).f64(k.pos[2]);
    w.f32(yaw_rad(k.rot[0]))
        .f32(pitch_rad(k.rot[1]))
        .f32(yaw_rad(k.rot[2]));
}

pub(super) fn write_move_zero(w: &mut Writer, id: u32) {
    w.u32(id)
        .f64(0.0)
        .f64(0.0)
        .f64(0.0)
        .f32(0.0)
        .f32(0.0)
        .f32(0.0);
}

pub(super) fn write_skin_msg(w: &mut Writer, id: u32, key: &str) {
    let mut parts = key.splitn(3, '|');
    let flags: u8 = parts.next().and_then(|f| f.parse().ok()).unwrap_or(0);
    let skin = parts.next().unwrap_or("");
    let cape = parts.next().unwrap_or("");
    let at = w.begin(s::SKIN);
    w.u32(id).u8(flags).str(skin).str(cape);
    w.end(at);
}

pub(super) fn write_states(w: &mut Writer, list: &[(u32, u64)]) {
    let n = list.len().min(0xffff);
    let at = w.begin(s::ESTATE);
    w.u16(n as u16);
    for &(id, v) in &list[..n] {
        w.u32(id).u8((v & 255) as u8).u32((v >> 8) as u32);
    }
    w.end(at);
}

pub(super) fn write_lightning(w: &mut Writer, [x, y, z]: [f64; 3]) {
    let at = w.begin(s::LIGHTNING);
    w.f64(x).f64(y).f64(z);
    w.end(at);
}
