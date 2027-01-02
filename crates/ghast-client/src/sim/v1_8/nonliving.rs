//! 1.8.9: the client-side physics of the tracked non-living entities
//! ([`crate::Interests::ENTITY_PHYSICS`]): projectiles, item entities, experience orbs, primed
//! TNT and falling blocks run their own tick on the client every client tick
//! (`World.checkChunk`), with the client's side of the rules
//! (`ghast_physics::v1_8::{projectile, drop}`, oracle-proven per kind).
//!
//! The physics state is the client's copy of the entity. Each packet the tracker applied is
//! handed to the copy the way `ClientPlayNetworkHandler` does it, and the copy is written back
//! to the tracker ([`ghast_entity::v1_8::Tracker::client_simulated`]):
//!
//! * spawn (`onEntitySpawn`): the entity the client constructs at the packet's position (a
//!   hurting projectile's acceleration from the packet's motion), the packet's rotation, then
//!   `setVelocityClient` with the packet's motion when the object data is above 0 after the
//!   client's resets; an item's, orb's and TNT's constructor motion comes from an unseeded
//!   random — here the packet's motion (0 without one), which the velocity packet a server
//!   sends after a spawn replaces;
//! * relative moves, the bare `entity` packet and teleports (`onEntityUpdate`,
//!   `onEntityPosition`; a teleport within 1/32, 1/64 vertically, of the copy keeps the copy's
//!   position): `updateTrackedPositionAndAngles` — thrown items, hurting projectiles, items,
//!   orbs, TNT and falling blocks move there and are pushed up onto the block boxes they run
//!   into, an arrow just moves, a fishing bobber interpolates toward it over 3 ticks; the
//!   ground flag is the packet's;
//! * velocity (`setVelocityClient`): a thrown item or an arrow with a previous rotation of
//!   0 / 0 also turns to the motion; a bobber keeps the motion for its next position packet;
//! * entity data: a dangerous wither skull.
//!
//! A 1.8 client ticks every entity filed in a loaded chunk, and keeps ticking it wherever it
//! goes; one spawned in an unloaded column is filed (and ticks) once a packet moves it into a
//! loaded one. The client discards a TNT whose fuse ran out, a falling block of air and an
//! entity below y −64.
//!
//! An orb follows the nearest player within 8 blocks (`World.getClosestPlayer` every 20 +
//! `id % 100` ticks of its clock): ours (first in `World.playerEntities`, ticked before every
//! entity) and the others in spawn order, each where it is when the orb ticks (one spawned
//! after the orb is read before its interpolation step), 1.62 high at the eyes (1.54
//! sneaking: its entity flags, which this table reads itself), spectators by their tab-list
//! entry. An orb keeps following a player object that left the world.
//!
//! A falling block whose first tick finds its own block (the same block, any meta) at its cell
//! sets that cell to air in the client world. The writes follow the entity loop; vanilla
//! writes during the falling block's tick, so an entity ticked after it in the same tick sees
//! the cell one tick later here.
//!
//! Not simulated: entity hits, pickup, merging (the client runs none of them),
//! passengers, other entities' boxes in the position packets' push-up (boats, minecarts), a hurting projectile
//! spawned without motion (NaN acceleration in vanilla), and the random draws of a client
//! entity (unseeded in vanilla; seeded with the entity id here).

use std::collections::HashMap;

use super::*;
use crate::sim::shared::PlayerFacts;
use ghast_entity::EntityType;
use ghast_physics::v1_8::Side;
use ghast_physics::v1_8::drop::{self, Drop, DropKind, OrbPlayer};
use ghast_physics::v1_8::projectile::{self, Projectile, ProjectileKind};

#[derive(Debug)]
enum State {
    Projectile(Projectile),
    Drop(Drop),
}

/// One simulated entity.
#[derive(Debug)]
struct Entry {
    state: State,
    /// `updateNeeded`: filed in a loaded chunk.
    filed: bool,
    /// Its place in `World.loadedEntityList`.
    seq: u64,
}

/// A position / motion / rotation / ground update for the tracker.
type Update = (i32, [f64; 3], [f64; 3], [f32; 2], bool);

/// The simulated entities (a side table: only while [`crate::Interests::ENTITY_PHYSICS`] is on).
#[derive(Debug, Default)]
pub(super) struct NonLiving18 {
    map: HashMap<i32, Entry>,
    updates: Vec<Update>,
    discards: Vec<i32>,
    /// The order of `World.loadedEntityList` (spawn order) for the entries and the players.
    seq: u64,
    /// Player entities: their entity flags (index 0: 0x02 sneaking) and place in the list.
    flags: HashMap<i32, (u8, u64)>,
    idents: crate::sim::shared::PlayerIdents,
    /// Orbs are simulated: the other players' drawn positions before this tick's entity ticks.
    pre: Vec<(i32, [f64; 3])>,
    /// `World.playerEntities` after the entity ticks: each player, its position before them
    /// and its place in the tick order.
    players: Vec<(OrbPlayer, [f64; 3], u64)>,
    /// The players one orb reads.
    seen: Vec<OrbPlayer>,
    /// This tick's falling blocks that cleared their own block on their first tick.
    cleared: Vec<[i32; 3]>,
}

impl NonLiving18 {
    /// Forgets every entity (a new world, a new tracker).
    pub(super) fn clear(&mut self) {
        self.map.clear();
        self.flags.clear();
        self.idents.clear();
    }

    fn has_orbs(&self) -> bool {
        self.map
            .values()
            .any(|en| matches!(&en.state, State::Drop(d) if d.kind() == DropKind::ExperienceOrb))
    }
}

/// `PlayerEntity.getEyeHeight` of 1.8.9: 1.62, 0.08 lower while sneaking (sleeping: 0.2, 0.08
/// lower while sneaking).
fn eye_height(sneaking: bool, asleep: bool) -> f32 {
    let f = if asleep { 0.2f32 } else { 1.62 };
    if sneaking { f - 0.08 } else { f }
}

/// `WitherSkullEntity`'s invulnerable (dangerous) flag: entity data 10, a byte.
const SKULL_DANGEROUS: u8 = 10;

#[derive(Clone, Copy)]
enum Kind {
    Projectile(ProjectileKind),
    Drop(DropKind),
}

/// The kind of a 1.8 object type (`onEntitySpawn`'s type byte).
fn kind_of(t: EntityType) -> Option<Kind> {
    use Kind::{Drop as D, Projectile as P};
    Some(match t {
        EntityType::ExperienceOrb => D(DropKind::ExperienceOrb),
        EntityType::LegacyObject(o) => match o {
            2 => D(DropKind::Item),
            50 => D(DropKind::PrimedTnt),
            70 => D(DropKind::FallingBlock),
            60 => P(ProjectileKind::Arrow),
            61 => P(ProjectileKind::Snowball),
            62 => P(ProjectileKind::Egg),
            65 => P(ProjectileKind::EnderPearl),
            73 => P(ProjectileKind::SplashPotion),
            75 => P(ProjectileKind::ExperienceBottle),
            63 => P(ProjectileKind::LargeFireball),
            64 => P(ProjectileKind::SmallFireball),
            66 => P(ProjectileKind::WitherSkull),
            90 => P(ProjectileKind::FishingBobber),
            _ => return None,
        },
        _ => return None,
    })
}

/// Object types whose object data the client resets to 0 before it applies the motion.
fn data_reset(t: u8) -> bool {
    matches!(t, 63 | 64 | 66 | 70 | 71 | 73 | 75 | 77 | 90)
}

/// The column at `pos` is loaded.
fn column_loaded(w: &ghast_world::v1_8::World, pos: [f64; 3]) -> bool {
    w.is_column_loaded((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4)
}

impl Sim18 {
    /// Switches the client-side physics of the non-living entities on or off.
    pub(super) fn set_nonliving(&mut self, on: bool) {
        if on == self.nonliving.is_some() {
            return;
        }
        // Entities spawned before are known again once the server sends them again.
        self.nonliving = on.then(Box::default);
        // entity data packets (entity_packet_ids)
        self.filter_dirty = true;
    }

    /// A packet the simulated entities care about, after the tracker applied it.
    #[cold]
    #[inline(never)]
    pub(super) fn nonliving_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::defs::p47::types::EntityMetadataValue as V;
        use ghast_protocol::v1_8::play::clientbound as cb;
        let (Some(n), Some(t)) = (&mut self.nonliving, &mut self.entities) else {
            return Ok(());
        };
        let world = &self.world;
        let mut r = ghast_protocol::Reader::new(&raw.body);
        let id = match raw.id {
            cb::id::LOGIN => {
                n.clear();
                return Ok(());
            }
            cb::id::SPAWN_ENTITY | cb::id::SPAWN_ENTITY_EXPERIENCE_ORB => {
                let id = r.read_varint()?;
                n.map.remove(&id);
                n.flags.remove(&id);
                let Some(e) = t.get(id) else {
                    return Ok(());
                };
                let Some(state) = spawned(e) else {
                    return Ok(());
                };
                // addEntityToChunk: filed when its column is loaded.
                let filed = column_loaded(world, e.position());
                n.seq += 1;
                let seq = n.seq;
                n.map.insert(id, Entry { state, filed, seq });
                id
            }
            cb::id::SPAWN_ENTITY_LIVING | cb::id::SPAWN_ENTITY_PAINTING => {
                // A new entity of another kind under the id: no simulation state is left over.
                let id = r.read_varint()?;
                n.map.remove(&id);
                n.flags.remove(&id);
                return Ok(());
            }
            cb::id::NAMED_ENTITY_SPAWN => {
                // Another player: a new object at the end of the lists, with its entity flags.
                let p: cb::NamedEntitySpawn = raw.decode_as()?;
                let id = p.entity_id;
                n.map.remove(&id);
                if !t.get(id).is_some_and(ghast_entity::Entity::is_player) {
                    return Ok(());
                }
                let flags = p
                    .metadata
                    .iter()
                    .find_map(|m| match (m.key, &m.value) {
                        (0, V::Byte(b)) => Some(*b as u8),
                        _ => None,
                    })
                    .unwrap_or(0);
                n.seq += 1;
                n.flags.insert(id, (flags, n.seq));
                if n.idents.spawned(id, |i| t.get(i).is_some()) {
                    n.flags.retain(|&i, _| t.get(i).is_some());
                }
                return Ok(());
            }
            cb::id::ENTITY_VELOCITY => {
                let id = r.read_varint()?;
                let (Some(en), Some(e)) = (n.map.get_mut(&id), t.get(id)) else {
                    return Ok(());
                };
                match &mut en.state {
                    State::Projectile(p) => p.set_velocity_client(e.velocity()),
                    State::Drop(d) => d.set_vel(e.velocity()),
                }
                id
            }
            cb::id::REL_ENTITY_MOVE
            | cb::id::ENTITY_MOVE_LOOK
            | cb::id::ENTITY_LOOK
            | cb::id::ENTITY
            | cb::id::ENTITY_TELEPORT => {
                let id = r.read_varint()?;
                let (Some(en), Some(e)) = (n.map.get_mut(&id), t.get(id)) else {
                    return Ok(());
                };
                let target = e.position();
                // onEntityPosition: a copy within 1/32 (1/64 vertically) of the packet's
                // position stays where it is.
                let to = |at: [f64; 3]| {
                    if raw.id == cb::id::ENTITY_TELEPORT
                        && (at[0] - target[0]).abs() < 0.03125
                        && (at[1] - target[1]).abs() < 0.015625
                        && (at[2] - target[2]).abs() < 0.03125
                    {
                        at
                    } else {
                        target
                    }
                };
                // The rotation: the packet's, or the copy's own (the tracker holds it).
                let (yaw, pitch) = (e.yaw(), e.pitch());
                match &mut en.state {
                    State::Projectile(p) => {
                        p.set_tracked_position(to(p.pos()), yaw, pitch, world);
                        p.set_on_ground(e.on_ground());
                    }
                    State::Drop(d) => {
                        d.set_tracked_position(to(d.pos()), world);
                        d.set_on_ground(e.on_ground());
                    }
                }
                id
            }
            cb::id::ENTITY_METADATA => {
                let id = r.read_varint()?;
                if t.get(id).is_some_and(ghast_entity::Entity::is_player) {
                    // A player's entity flags (sneaking; one spawned before the physics was
                    // on counts as first in the list).
                    let f = n.flags.entry(id).or_insert((0, 0));
                    let m: cb::EntityMetadata = raw.decode_as()?;
                    for m in &m.metadata {
                        if let (0, V::Byte(b)) = (m.key, &m.value) {
                            f.0 = *b as u8;
                        }
                    }
                    // a followed player's eye height changes at once
                    let eye = eye_height(f.0 & 0x02 != 0, false);
                    n.idents.eye_changed(id, eye);
                    return Ok(());
                }
                let Some(State::Projectile(p)) = n.map.get_mut(&id).map(|en| &mut en.state) else {
                    return Ok(());
                };
                if p.kind() != ProjectileKind::WitherSkull {
                    return Ok(());
                }
                let m: cb::EntityMetadata = raw.decode_as()?;
                for m in &m.metadata {
                    if let (SKULL_DANGEROUS, V::Byte(b)) = (m.key, &m.value) {
                        p.set_dangerous(*b == 1);
                    }
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        // The copy as the handler left it.
        if let Some(en) = n.map.get(&id) {
            let (pos, vel, rot, g) = copy_of(&en.state, t.get(id));
            t.client_simulated(id, pos, vel, rot, g);
        }
        Ok(())
    }

    /// Before the other entities' interpolation steps: where the other players are, when an
    /// orb may read them before their own tick. Called only with a tracker and simulated
    /// entities (the plain tick tests neither).
    #[cold]
    #[inline(never)]
    pub(super) fn nonliving_before_tick(n: &mut NonLiving18, t: &ghast_entity::v1_8::Tracker) {
        n.pre.clear();
        if !n.has_orbs() {
            return;
        }
        n.pre.extend(
            t.iter()
                .filter(|e| e.is_player())
                .map(|e| (e.id(), e.drawn_position())),
        );
    }

    /// `World.playerEntities` for the orbs: ours first (where this tick's movement left it),
    /// then the others in spawn order, after the entity ticks, each with its position before
    /// them; then the followed players that left the world.
    fn orb_players(&mut self) {
        let (Some(n), Some(t)) = (&mut self.nonliving, &self.entities) else {
            return;
        };
        n.players.clear();
        if !n.has_orbs() {
            return;
        }
        let NonLiving18 {
            map,
            flags,
            idents,
            pre,
            players,
            ..
        } = &mut **n;
        let p = &self.player;
        let me = t.self_id().unwrap_or(i32::MIN);
        let own = OrbPlayer::new(
            me,
            p.pos,
            eye_height(p.input.sneak && !self.asleep, self.asleep),
        )
        .with_spectator(p.spectator);
        players.push((own, p.pos, 0));
        flags.retain(|&id, _| t.get(id).is_some_and(ghast_entity::Entity::is_player));
        for e in t.iter().filter(|e| e.is_player() && e.id() != me) {
            let id = e.id();
            // A player spawned before the physics was on: first in the list, flags unknown.
            let (f, seq) = flags.get(&id).copied().unwrap_or((0, 0));
            let now = e.drawn_position();
            let before = pre.iter().find(|q| q.0 == id).map_or(now, |q| q.1);
            let ident = idents.of(id);
            let uuid = e.uuid();
            // AbstractClientPlayerEntity.isSpectator: the tab-list entry, looked up each time.
            let spectator = t.tab_game_mode(&uuid) == Some(3);
            let eye = eye_height(f & 0x02 != 0, false);
            idents.seen(
                ident,
                PlayerFacts {
                    uuid,
                    #[cfg(ghast_modern)]
                    generation: 0,
                    spectator,
                    pos: now,
                    eye_height: eye,
                },
            );
            players.push((
                OrbPlayer::new(ident, now, eye).with_spectator(spectator),
                before,
                seq,
            ));
        }
        players[1..].sort_by_key(|q| q.2);
        for en in map.values() {
            let State::Drop(d) = &en.state else { continue };
            let Some(ident) = d.following() else { continue };
            if players.iter().any(|q| q.0.id == ident) {
                continue;
            }
            let Some(mut f) = idents.facts(ident) else {
                continue;
            };
            f.spectator = t.tab_game_mode(&f.uuid) == Some(3);
            idents.seen(ident, f);
            let gone = OrbPlayer::new(ident, f.pos, f.eye_height)
                .with_spectator(f.spectator)
                .with_removed(true);
            players.push((gone, f.pos, u64::MAX));
        }
        idents.retain(|k| players.iter().any(|q| q.0.id == k));
    }

    /// One client tick of the simulated entities (`World.checkChunk` of each one that is not
    /// riding).
    #[cold]
    #[inline(never)]
    pub(super) fn tick_nonliving(&mut self) {
        if self.nonliving.as_ref().is_none_or(|n| n.map.is_empty()) {
            return;
        }
        self.orb_players();
        let (Some(n), Some(t)) = (&mut self.nonliving, &mut self.entities) else {
            return;
        };
        let world = &self.world;
        let NonLiving18 {
            map,
            updates,
            discards,
            players,
            seen,
            cleared,
            ..
        } = &mut **n;
        updates.clear();
        discards.clear();
        map.retain(|&id, en| {
            let Some(e) = t.get(id) else {
                return false;
            };
            if e.vehicle().is_some() {
                return true;
            }
            if !en.filed {
                // Not filed in a chunk: no tick; it is filed once its column is loaded.
                if let State::Projectile(p) = &mut en.state {
                    p.skip_tick();
                }
                en.filed = column_loaded(world, e.position());
                return true;
            }
            match &mut en.state {
                State::Projectile(p) => {
                    projectile::tick_projectile(p, Side::Client, world);
                    if p.removed() {
                        discards.push(id);
                        return false;
                    }
                }
                State::Drop(d) => {
                    seen.clear();
                    if d.kind() == DropKind::ExperienceOrb {
                        // A player before the orb in the list has ticked already.
                        seen.extend(players.iter().map(|&(p, before, seq)| {
                            let mut p = p;
                            if seq > en.seq {
                                p.pos = before;
                            }
                            p
                        }));
                    }
                    drop::tick_drop_near(d, Side::Client, world, seen);
                    // A falling block's first tick on its own block cleared that block.
                    if d.time() == 1
                        && let Some(c) = d.cleared_block()
                    {
                        cleared.push(c);
                        // Written into the world below: a block put back there is solid.
                        d.cleared_block_written();
                    }
                    if d.removed() {
                        discards.push(id);
                        return false;
                    }
                }
            }
            let (pos, vel, rot, g) = copy_of(&en.state, Some(e));
            updates.push((id, pos, vel, rot, g));
            true
        });
        for &(id, pos, vel, rot, g) in updates.iter() {
            t.client_simulated(id, pos, vel, rot, g);
        }
        for &id in discards.iter() {
            t.client_discarded(id);
        }
        if !cleared.is_empty() {
            self.clear_own_blocks();
        }
    }

    /// `FallingBlockEntity.tick` on the client: a falling block whose first tick found its own
    /// block (the same block, any meta) at its cell set that cell to air in the client world
    /// (no neighbour state is stored before 1.13). Written after the entity loop; vanilla
    /// writes during the entity's tick, so an entity ticked after it in the same tick sees the
    /// cell one tick later here.
    #[cold]
    #[inline(never)]
    fn clear_own_blocks(&mut self) {
        let Some(n) = self.nonliving.as_mut() else {
            return;
        };
        let cells = std::mem::take(&mut n.cleared);
        for &[x, y, z] in &cells {
            let old = self.world.block_state(x, y, z);
            self.head_change(x, y, z, old, false);
            self.world
                .set_block_state(x, y, z, ghast_data::v1_8::BlockState::AIR);
        }
        if let Some(n) = self.nonliving.as_mut() {
            n.cleared = cells;
            n.cleared.clear();
        }
    }
}

/// Position, motion, rotation and ground flag of the client copy (a drop keeps the tracker's
/// rotation: its tick never turns it).
fn copy_of(s: &State, e: Option<&ghast_entity::Entity>) -> ([f64; 3], [f64; 3], [f32; 2], bool) {
    match s {
        State::Projectile(p) => (p.pos(), p.vel(), [p.yaw(), p.pitch()], p.on_ground()),
        State::Drop(d) => (
            d.pos(),
            d.vel(),
            e.map_or([0.0; 2], |e| [e.yaw(), e.pitch()]),
            d.on_ground(),
        ),
    }
}

/// The client's copy of a freshly spawned entity (`onEntitySpawn` / `onExperienceOrbSpawn`): the
/// constructor at the packet's position, the packet's rotation, then the packet's motion through
/// `setVelocityClient` when the object data (after the client's resets) is above 0. `None` for
/// other types. Its random is seeded with the entity id.
fn spawned(e: &ghast_entity::Entity) -> Option<State> {
    let ty = e.entity_type();
    let pos = e.position();
    // The packet's motion (the tracker reads it when the data is above 0).
    let packet_vel = e.velocity();
    let seed = i64::from(e.id());
    let applies = match ty {
        EntityType::LegacyObject(o) => !data_reset(o) && e.data() > 0,
        _ => false,
    };
    Some(match kind_of(ty)? {
        Kind::Projectile(k) => {
            // Only a hurting projectile's constructor reads the motion (its acceleration).
            let mut p = Projectile::new(k, pos, packet_vel).with_random_seed(seed);
            p.set_vel([0.0; 3]);
            p.set_rotation(e.yaw(), e.pitch());
            if applies {
                p.set_velocity_client(packet_vel);
            }
            State::Projectile(p)
        }
        Kind::Drop(k) => {
            let mut d = Drop::new(k, pos, [0.0; 3])
                .with_id(e.id())
                .with_random_seed(seed);
            if k == DropKind::FallingBlock {
                // The block from the data (id | meta << 12).
                let raw = e.data() & 0xFFFF;
                d = d.with_block(ghast_data::v1_8::BlockState::from_raw_vanilla(
                    (((raw & 4095) as u16) << 4) | ((raw >> 12) & 15) as u16,
                ));
            } else if k != DropKind::ExperienceOrb {
                d.set_vel(packet_vel);
            }
            State::Drop(d)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The flags kept of other players do not grow with everybody who ever came near.
    #[test]
    fn player_flags_stay_bounded() {
        use ghast_protocol::v1_8::play::clientbound as cb;
        let mut s = Sim18::new();
        s.set_entities(Some(ghast_entity::Config::default()));
        s.set_nonliving(true);
        for id in 1..2000 {
            let p = cb::NamedEntitySpawn {
                entity_id: id,
                player_uuid: uuid::Uuid::from_u128(id as u128),
                x: 0,
                y: 2048,
                z: 0,
                yaw: 0,
                pitch: 0,
                current_item: 0,
                metadata: Vec::new(),
            };
            s.world_packet(&RawPacket::from_packet(&p).unwrap())
                .unwrap();
            let n = s.nonliving.as_ref().unwrap();
            assert!(n.flags.contains_key(&id) && n.flags.contains_key(&1));
            assert!(n.flags.len() <= 65, "{id}: {}", n.flags.len());
            // (the first one stays)
            if id > 1 {
                let gone = cb::EntityDestroy {
                    entity_ids: vec![id],
                };
                s.world_packet(&RawPacket::from_packet(&gone).unwrap())
                    .unwrap();
            }
        }
    }
}
