//! What happens for a moment: raw packets with effects, arm swings, chest lids, cracks.

use bytes::Bytes;
use ghast_client::RawInbound;
use ghast_protocol::BlockPos;
use ghast_protocol::v1_8::play::clientbound as cb;

use super::beings::Reader;
use super::entities::write_lightning;
use super::{BotView, Feed, now_ms};
use crate::limits::finite;
use crate::moments::Moment;
use crate::protocol::{Explosion, FX_EVENT, Particle, SELF, Writer, event, s, write_explosion};
use crate::protocol2 as p2;

/// Particle packets, world events and explosions told in one tick, each.
const MOST: usize = 64;
/// Broken blocks told of an explosion.
const MOST_OFFSETS: usize = 4096;

/// A block being broken (x, y, z) and its stage (0 to 9).
pub(super) type Crack = (i32, i32, i32, u8);

impl Feed {
    pub(super) fn near(&self, x: f64, y: f64, z: f64) -> bool {
        let Some(p) = self.pose else { return false };
        (x + y + z).is_finite()
            && (x - p.pos.x).abs() < 64.0
            && (y - p.pos.y).abs() < 64.0
            && (z - p.pos.z).abs() < 64.0
    }

    pub(super) fn push_particle(&mut self, m: Particle) {
        if self.particles.len() < 64 && self.near(m.x, m.y, m.z) {
            self.particles.push(m);
        }
    }

    pub(super) fn event(&mut self, id: i32, ev: u8) {
        if id == self.self_id {
            self.events.push((SELF, ev));
        } else if self.known.contains_key(&id) {
            self.events.push((id as u32, ev));
        }
    }

    /// Revision 2: a packet about something that happens for a moment.
    pub(super) fn moment(&mut self, id: i32, body: &Bytes, v: &dyn BotView) {
        let Some(version) = self.version else { return };
        let Some(m) = (version.moment)(id, body) else {
            return;
        };
        let fx = self.wanted & p2::channel::FX != 0;
        match m {
            Moment::Entity(id, code) => self.event(id, code),
            Moment::Bed(id, at) => {
                self.sleeping.insert(id, [at.x, at.y, at.z]);
                self.estate_dirty.insert(id);
            }
            Moment::Woke(id) => {
                self.sleeping.remove(&id);
                self.estate_dirty.insert(id);
            }
            Moment::Picked { what, by } => {
                if self.known.contains_key(&what) {
                    let by = if by == self.self_id { SELF } else { by as u32 };
                    let at = self.reliable.begin(s::COLLECT);
                    self.reliable.u32(what as u32).u32(by);
                    self.reliable.end(at);
                }
            }
            Moment::Lightning(at) => write_lightning(&mut self.fx, at),
            Moment::Particles(p) if fx && self.sprays.len() < MOST && self.near_at(p.at) => {
                let mut data = p.data;
                if let Some(item) = &p.item {
                    let mut reader = Reader {
                        version,
                        me: self.self_id,
                        view: v,
                        skins: &self.skins,
                        proxy: self.skin_proxy.as_ref(),
                        waits: &mut self.item_waits,
                    };
                    data["item"] = reader.items(|items| items.slot(Some(item)));
                }
                self.sprays.push(p2::Particles {
                    name: p.name.into(),
                    at: p.at,
                    spread: p.spread.map(|f| finite(f, 0.0)),
                    speed: p.speed.map(|f| finite(f, 0.0)),
                    // (as many as the game shows at most)
                    count: p.count.clamp(0, 16384) as u16,
                    even: p.even,
                    data,
                });
            }
            Moment::World(event, at, data)
                if fx
                    && self.world_events.len() < MOST
                    && self.near(f64::from(at.x), f64::from(at.y), f64::from(at.z)) =>
            {
                self.world_events.push(([at.x, at.y, at.z], event, data));
            }
            Moment::Explosion(b) if fx && self.blasts.len() < MOST && self.near_at(b.at) => {
                let mut offsets = b.offsets;
                offsets.truncate(MOST_OFFSETS);
                self.blasts.push(p2::Blast {
                    at: b.at,
                    radius: finite(b.radius, 0.0),
                    blocks: b.blocks.min(0xffff) as u16,
                    particle: b.particle.unwrap_or_default().into(),
                    offsets,
                });
            }
            Moment::Particles(_) | Moment::World(..) | Moment::Explosion(_) => {}
        }
    }

    fn near_at(&self, [x, y, z]: [f64; 3]) -> bool {
        self.near(x, y, z)
    }

    /// The channel `FX` of this tick.
    pub(super) fn fx_frame(&mut self) -> Option<Bytes> {
        let mut w = Writer::default();
        p2::write_world_events(&mut w, &self.world_events);
        self.world_events.clear();
        for b in self.blasts.drain(..) {
            b.write(&mut w);
        }
        p2::write_particles(&mut w, &self.sprays);
        self.sprays.clear();
        (!w.is_empty()).then(|| Bytes::from(w.into_vec()))
    }

    pub(super) fn fx_packet(&mut self, p: &RawInbound, _v: &dyn BotView) {
        use ghast_protocol::Decode as _;
        let mut r = ghast_protocol::Reader::new(&p.body);
        match p.id {
            cb::id::ANIMATION => {
                if let Ok(a) = cb::Animation::decode(&mut r) {
                    match a.animation {
                        0 => self.event(a.entity_id, event::SWING),
                        1 => self.event(a.entity_id, event::HURT),
                        2 if self.sleeping.remove(&a.entity_id).is_some() => {
                            self.estate_dirty.insert(a.entity_id);
                        }
                        _ => {}
                    }
                }
            }
            cb::id::ENTITY_STATUS => {
                if let Ok(st) = cb::EntityStatus::decode(&mut r) {
                    match st.entity_status {
                        2 => self.event(st.entity_id, event::HURT),
                        3 => self.event(st.entity_id, event::DEATH),
                        _ => {}
                    }
                }
            }
            cb::id::BED => {
                if let Ok(b) = cb::Bed::decode(&mut r) {
                    let l = b.location;
                    self.sleeping.insert(b.entity_id, [l.x, l.y, l.z]);
                    self.estate_dirty.insert(b.entity_id);
                    if self.known.contains_key(&b.entity_id) {
                        self.moved.push(b.entity_id);
                    }
                }
            }
            cb::id::COLLECT => {
                if let Ok(c) = cb::Collect::decode(&mut r)
                    && self.known.contains_key(&c.collected_entity_id)
                {
                    let to = if c.collector_entity_id == self.self_id {
                        SELF
                    } else {
                        c.collector_entity_id as u32
                    };
                    let at = self.reliable.begin(s::COLLECT);
                    self.reliable.u32(c.collected_entity_id as u32).u32(to);
                    self.reliable.end(at);
                }
            }
            cb::id::BLOCK_ACTION => {
                if let Ok(b) = cb::BlockAction::decode(&mut r) {
                    // chest, trapped chest, ender chest: action 1 carries the viewer count
                    if b.byte1 == 1 && matches!(b.block_id, 54 | 130 | 146) {
                        self.lid(b.location, b.byte2);
                    }
                }
            }
            cb::id::BLOCK_BREAK_ANIMATION => {
                if let Ok(b) = cb::BlockBreakAnimation::decode(&mut r) {
                    self.crack(b.entity_id, b.location, b.destroy_stage);
                }
            }
            cb::id::WORLD_PARTICLES => {
                if let Ok(w) = cb::WorldParticles::decode(&mut r) {
                    let d: &[i32] = match &w.data {
                        cb::WorldParticlesData::Case36(d)
                        | cb::WorldParticlesData::Case37(d)
                        | cb::WorldParticlesData::Case38(d) => d,
                        cb::WorldParticlesData::Other => &[],
                    };
                    let d0 = d.first().copied().unwrap_or(0);
                    let data = match w.particle_id {
                        37 | 38 => ((d0 & 4095) << 4) | ((d0 >> 12) & 15),
                        36 => (d0 << 4) | (d.get(1).copied().unwrap_or(0) & 15),
                        _ => 0,
                    };
                    self.push_particle(Particle {
                        id: (w.particle_id & 255) as u8,
                        x: f64::from(w.x),
                        y: f64::from(w.y),
                        z: f64::from(w.z),
                        ox: w.offset_x,
                        oy: w.offset_y,
                        oz: w.offset_z,
                        speed: w.particle_data,
                        count: w.particles.clamp(0, 65535) as u16,
                        data: (data & 0xffff) as u16,
                    });
                }
            }
            cb::id::WORLD_EVENT => {
                if let Ok(e) = cb::WorldEvent::decode(&mut r)
                    && matches!(e.effect_id, 2000 | 2004 | 2005)
                {
                    let l = e.location;
                    self.push_particle(Particle {
                        id: FX_EVENT + (e.effect_id - 2000) as u8,
                        x: f64::from(l.x),
                        y: f64::from(l.y),
                        z: f64::from(l.z),
                        ox: 0.0,
                        oy: 0.0,
                        oz: 0.0,
                        speed: 0.0,
                        count: 1,
                        data: (e.data & 0xffff) as u16,
                    });
                }
            }
            cb::id::EXPLOSION => {
                if let Ok(e) = cb::Explosion::decode(&mut r) {
                    let (x, y, z) = (f64::from(e.x), f64::from(e.y), f64::from(e.z));
                    if self.near(x, y, z) {
                        let blocks = e
                            .affected_block_offsets
                            .iter()
                            .map(|b| [b.x, b.y, b.z])
                            .collect();
                        write_explosion(
                            &mut self.fx,
                            &Explosion {
                                x,
                                y,
                                z,
                                radius: e.radius,
                                blocks,
                            },
                        );
                    }
                }
            }
            cb::id::SPAWN_ENTITY_WEATHER => {
                if let Ok(w) = cb::SpawnEntityWeather::decode(&mut r)
                    && w.r#type == 1
                {
                    let at = self.fx.begin(s::LIGHTNING);
                    self.fx
                        .f64(f64::from(w.x) / 32.0)
                        .f64(f64::from(w.y) / 32.0)
                        .f64(f64::from(w.z) / 32.0);
                    self.fx.end(at);
                }
            }
            cb::id::UPDATE_TIME => {
                if let Ok(t) = cb::UpdateTime::decode(&mut r) {
                    let first = self.time.is_none();
                    self.time = Some((now_ms(), t.age as f64, t.time as f64));
                    if first {
                        self.time_message();
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn close_animation(&mut self, v: &dyn BotView) {
        self.close_states(v);
        if !self.events.is_empty() {
            let n = self.events.len().min(0xffff);
            let at = self.reliable.begin(s::EVENTS);
            self.reliable.u16(n as u16);
            for &(id, ev) in &self.events[..n] {
                self.reliable.u32(id).u8(ev);
            }
            self.reliable.end(at);
            self.events.clear();
        }
        if !self.chest_dirty.is_empty() {
            let list = std::mem::take(&mut self.chest_dirty);
            write_lids(&mut self.reliable, self.rev2, &list);
        }
    }

    /// So many players look into the chest or shulker box at `p` now.
    fn lid(&mut self, p: BlockPos, viewers: u8) {
        let k = (p.x, p.y, p.z);
        if self.chests.get(&k).copied().unwrap_or(0) == viewers {
            return;
        }
        if viewers > 0 {
            self.chests.insert(k, viewers);
        } else {
            self.chests.remove(&k);
        }
        self.chest_dirty.push((p.x, p.y, p.z, viewers));
    }

    /// The open lids for a page that connects.
    pub(super) fn snapshot_lids(&self, w: &mut Writer) {
        if self.chests.is_empty() {
            return;
        }
        let list: Vec<_> = (self.chests.iter())
            .map(|(&(x, y, z), &n)| (x, y, z, n))
            .collect();
        write_lids(w, self.rev2, &list);
    }

    /// Revision 2: a block event. Those of containers say how many look into them.
    pub(super) fn block_event(&mut self, p: BlockPos, a: u8, b: u8, v: &dyn BotView) {
        let (Some(version), Some(state)) = (self.version, v.raw_block(p.x, p.y, p.z)) else {
            return;
        };
        let block = (version.block)(state);
        if a == 1 && (block.ends_with("chest") || block.ends_with("shulker_box")) {
            self.lid(p, b);
        } else if self.near(f64::from(p.x), f64::from(p.y), f64::from(p.z)) {
            self.block_events.push(([p.x, p.y, p.z], a, b));
        }
    }

    /// `miner` broke the block at `l` up to `stage` (not 0 to 9: it stopped).
    pub(super) fn crack(&mut self, miner: i32, l: BlockPos, stage: i8) {
        if (0..=9).contains(&stage) {
            self.breaking
                .insert(miner, ((l.x, l.y, l.z, stage as u8), self.ticks));
        } else {
            self.breaking.remove(&miner);
        }
    }

    /// Writes the blocks being broken when they or their stages changed.
    pub(super) fn cracks(&mut self, v: &dyn BotView) {
        let mut list: Vec<Crack> = self.breaking.values().map(|c| c.0).collect();
        list.sort_unstable();
        if let Some((pos, progress)) = v.mining() {
            let stage = (progress * 10.0).floor() as i32 - 1;
            if stage >= 0 {
                list.push((pos.x, pos.y, pos.z, stage.min(9) as u8));
            }
        }
        if list == self.shown_cracks {
            return;
        }
        let mut m = Writer::with_capacity(16 + list.len() * 12);
        if self.rev2 {
            let marks: Vec<_> = list.iter().map(|c| ([c.0, c.1, c.2], c.3)).collect();
            p2::write_cracks(&mut m, &marks);
        } else {
            let at = m.begin(s::CRACKS);
            m.u16(list.len().min(0xffff) as u16);
            for &(x, y, z, stage) in list.iter().take(0xffff) {
                let state = self.page_state(v.raw_block(x, y, z).unwrap_or(0));
                m.i32(x)
                    .u8((y - self.lo).clamp(0, 255) as u8)
                    .i32(z)
                    .u16(state)
                    .u8(stage);
            }
            m.end(at);
        }
        let m = m.into_vec();
        self.reliable.bytes(&m);
        self.last_cracks = (!list.is_empty()).then_some(m);
        self.shown_cracks = list;
    }
}

fn write_lids(w: &mut Writer, rev2: bool, list: &[(i32, i32, i32, u8)]) {
    if rev2 {
        let lids: Vec<_> = list.iter().map(|l| ([l.0, l.1, l.2], l.3)).collect();
        p2::write_lids(w, &lids);
        return;
    }
    let n = list.len().min(0xffff);
    let at = w.begin(s::CHESTS);
    w.u16(n as u16);
    for &(x, y, z, v) in &list[..n] {
        w.i32(x).u8(y.clamp(0, 255) as u8).i32(z).u8(v);
    }
    w.end(at);
}
