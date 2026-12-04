//! 1.12.2: the client-side physics of the tracked non-living entities
//! ([`crate::Interests::ENTITY_PHYSICS`]): projectiles, item entities, experience orbs, primed
//! TNT and falling blocks run their own tick on the client every client tick
//! (`World.checkChunk`), with the client's side of the rules
//! (`ghast_physics::v1_12::{projectile, drop}`, oracle-proven per kind).
//!
//! The physics state is the client's copy of the entity. Each packet the tracker applied is
//! handed to the copy the way `ClientPlayNetworkHandler` does it, and the copy is written back
//! to the tracker ([`ghast_entity::v1_12::Tracker::client_simulated`]):
//!
//! * spawn (`onEntitySpawn`): the entity the client constructs (a falling block 0.01 higher than
//!   the packet's position, a hurting projectile's acceleration from the packet's motion), the
//!   packet's rotation, then `setVelocityClient` with the packet's motion when the object data
//!   is above 0 after the client's resets; an item's, orb's and TNT's constructor motion comes
//!   from an unseeded random — here the packet's motion (0 without one), which the velocity
//!   packet a server sends after a spawn replaces;
//! * relative moves and the bare `entity` packet (`onEntityUpdate`): the copy moves to the
//!   tracked position (`updatePosition`) with the packet's rotation or its own (`% 360`);
//!   teleports (`onEntityPosition`) keep the copy's position when it is within 1/32 (1/64
//!   vertically) of the packet's; a fishing bobber ignores both; the ground flag is the
//!   packet's;
//! * velocity (`setVelocityClient`): a thrown item or an arrow with a previous rotation of 0 / 0
//!   also turns to the motion;
//! * entity data: no gravity, a TNT's fuse, a dangerous wither skull, a tipped arrow's colour,
//!   a bobber's hooked entity (it follows the entity's drawn position at 0.8 of its height; the
//!   order of the entity's own tick against the bobber's is not modelled). A 1.12 server sends
//!   no bite flag: a bite reaches the client as the server's velocity packet.
//!
//! A 1.12 client ticks every entity it holds, loaded column or not; an entity spawned in an
//! unloaded column waits for its chunk (not simulated here). The client discards a TNT whose
//! fuse ran out, a falling block of air, a bobber without its player owner and an entity below
//! y −64.
//!
//! Not simulated: entity hits, pickup, merging, an orb following a player within 8 blocks,
//! passengers, the falling block's removal of its own block from the client world, a hurting
//! projectile spawned without motion (its acceleration is NaN in vanilla), and the random
//! draws of a client entity (unseeded in vanilla; seeded with the entity id here).

use std::collections::HashMap;

use super::*;
use ghast_entity::EntityType;
use ghast_physics::v1_12::Side;
use ghast_physics::v1_12::drop::{self, Drop, DropKind};
use ghast_physics::v1_12::projectile::{self, HookedEntity, Projectile, ProjectileKind};

#[derive(Debug)]
enum State {
    Projectile(Projectile),
    Drop(Drop),
}

/// One simulated entity.
#[derive(Debug)]
struct Entry {
    state: State,
    /// A bobber's hooked entity (`caughtEntity`: the tracked id named an entity the client has).
    hook: Option<i32>,
}

/// A position / motion / rotation / ground update for the tracker.
type Update = (i32, [f64; 3], [f64; 3], [f32; 2], bool);

/// The simulated entities (a side table: only while [`crate::Interests::ENTITY_PHYSICS`] is on).
#[derive(Debug, Default)]
pub(super) struct NonLiving12 {
    map: HashMap<i32, Entry>,
    updates: Vec<Update>,
    discards: Vec<i32>,
}

impl NonLiving12 {
    /// Forgets every entity (a new world, a new tracker).
    pub(super) fn clear(&mut self) {
        self.map.clear();
    }
}

/// Entity data indices (1.12.2: `Entity` defines 0 – 5, a subclass starts at 6).
mod data_index {
    pub(super) const NO_GRAVITY: u8 = 5;
    /// `WitherSkullEntity.CHARGED`, `TntEntity.FUSE`, `FishingBobberEntity.HOOK_ENTITY_ID`.
    pub(super) const FIRST: u8 = 6;
    /// `ArrowEntity.COLOR`.
    pub(super) const ARROW_COLOR: u8 = 7;
}

/// The kind of a 1.12 object type (`onEntitySpawn`'s type byte).
fn kind_of(t: EntityType) -> Option<State> {
    let pos = [0.0; 3];
    Some(match t {
        EntityType::ExperienceOrb => State::Drop(Drop::new(DropKind::ExperienceOrb, pos, pos)),
        EntityType::LegacyObject(o) => {
            let p = |k| Some(State::Projectile(Projectile::new(k, pos, pos)));
            let d = |k| Some(State::Drop(Drop::new(k, pos, pos)));
            return match o {
                2 => d(DropKind::Item),
                50 => d(DropKind::PrimedTnt),
                70 => d(DropKind::FallingBlock),
                60 => p(ProjectileKind::Arrow),
                91 => p(ProjectileKind::SpectralArrow),
                61 => p(ProjectileKind::Snowball),
                62 => p(ProjectileKind::Egg),
                65 => p(ProjectileKind::EnderPearl),
                // one `potion` object (splash or lingering by its stack; the same physics)
                73 => p(ProjectileKind::SplashPotion),
                75 => p(ProjectileKind::ExperienceBottle),
                63 => p(ProjectileKind::LargeFireball),
                64 => p(ProjectileKind::SmallFireball),
                66 => p(ProjectileKind::WitherSkull),
                93 => p(ProjectileKind::DragonFireball),
                90 => p(ProjectileKind::FishingBobber),
                _ => None,
            };
        }
        _ => return None,
    })
}

/// Object types whose object data the client resets to 0 before it applies the motion.
fn data_reset(t: u8) -> bool {
    matches!(t, 63 | 64 | 66 | 67 | 70 | 71 | 73 | 75 | 77 | 90 | 93)
}

impl Sim12 {
    /// Switches the client-side physics of the non-living entities on or off.
    pub(super) fn set_nonliving(&mut self, on: bool) {
        if on == self.nonliving.is_some() {
            return;
        }
        // Entities spawned before are known again once the server sends them again.
        self.nonliving = on.then(Box::default);
    }

    /// A packet the simulated entities care about, after the tracker applied it.
    #[cold]
    #[inline(never)]
    pub(super) fn nonliving_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::defs::p340::types::EntityMetadataValue as V;
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        let (Some(n), Some(t)) = (&mut self.nonliving, &mut self.entities) else {
            return Ok(());
        };
        let mut r = ghast_protocol::Reader::new(&raw.body);
        let id = match raw.id {
            cb::id::LOGIN => {
                n.clear();
                return Ok(());
            }
            cb::id::SPAWN_ENTITY | cb::id::SPAWN_ENTITY_EXPERIENCE_ORB => {
                let id = r.read_varint()?;
                n.map.remove(&id);
                // The spawn packet's motion (the tracker keeps it only when the client applies
                // it): uuid, type, x, y, z, pitch, yaw, data, then the motion.
                let packet_vel = if raw.id == cb::id::SPAWN_ENTITY {
                    r.skip(16 + 1 + 24 + 2 + 4)?;
                    [r.read_i16()?, r.read_i16()?, r.read_i16()?].map(|c| f64::from(c) / 8000.0)
                } else {
                    [0.0; 3]
                };
                let Some(e) = t.get(id) else {
                    return Ok(());
                };
                let Some(state) = spawned(e, packet_vel) else {
                    return Ok(());
                };
                n.map.insert(id, Entry { state, hook: None });
                id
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
                match &mut en.state {
                    // FishingBobberEntity.updateTrackedPositionAndAngles does nothing.
                    State::Projectile(p) if p.kind() == ProjectileKind::FishingBobber => {}
                    State::Projectile(p) => {
                        p.set_pos(to(p.pos()));
                        p.set_rotation(e.yaw() % 360.0, e.pitch() % 360.0);
                    }
                    State::Drop(d) => d.set_pos(to(d.pos())),
                }
                match &mut en.state {
                    State::Projectile(p) => p.set_on_ground(e.on_ground()),
                    State::Drop(d) => d.set_on_ground(e.on_ground()),
                }
                id
            }
            cb::id::ENTITY_METADATA => {
                let id = r.read_varint()?;
                let Some(en) = n.map.get_mut(&id) else {
                    return Ok(());
                };
                let p: cb::EntityMetadata = raw.decode_as()?;
                for m in &p.metadata {
                    match (&mut en.state, m.key, &m.value) {
                        (State::Projectile(p), data_index::NO_GRAVITY, V::Boolean(b)) => {
                            p.set_no_gravity(*b);
                        }
                        (State::Drop(d), data_index::NO_GRAVITY, V::Boolean(b)) => {
                            d.set_no_gravity(*b);
                        }
                        (State::Projectile(p), data_index::ARROW_COLOR, V::VarInt(c))
                            if p.kind() == ProjectileKind::Arrow =>
                        {
                            p.set_tipped(*c != -1);
                        }
                        (State::Projectile(p), data_index::FIRST, V::Boolean(b))
                            if p.kind() == ProjectileKind::WitherSkull =>
                        {
                            p.set_dangerous(*b);
                        }
                        (State::Projectile(p), data_index::FIRST, V::VarInt(h))
                            if p.kind() == ProjectileKind::FishingBobber =>
                        {
                            // onTrackedDataSet: caughtEntity = world.getEntityById(id - 1)
                            en.hook = (*h > 0).then(|| *h - 1).filter(|&i| t.get(i).is_some());
                            if en.hook.is_none() {
                                p.set_hooked(None);
                            }
                        }
                        (State::Drop(d), data_index::FIRST, V::VarInt(f))
                            if d.kind() == DropKind::PrimedTnt =>
                        {
                            d.set_fuse(*f);
                        }
                        _ => {}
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

    /// One client tick of the simulated entities (`World.checkChunk` of each one that is not
    /// riding: a 1.12 client ticks every entity it holds).
    #[cold]
    #[inline(never)]
    pub(super) fn tick_nonliving(&mut self) {
        let (Some(n), Some(t)) = (&mut self.nonliving, &mut self.entities) else {
            return;
        };
        if n.map.is_empty() {
            return;
        }
        let world = &self.world;
        let me = self.glide.own_id;
        let NonLiving12 {
            map,
            updates,
            discards,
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
            match &mut en.state {
                State::Projectile(p) => {
                    if p.kind() == ProjectileKind::FishingBobber {
                        // getOwner: the spawn's owner, a player.
                        let owner = e.data();
                        let pos = if owner == me || t.self_id() == Some(owner) {
                            Some([0.0; 3])
                        } else {
                            t.get(owner)
                                .filter(|o| o.is_player())
                                .map(ghast_entity::Entity::position)
                        };
                        p.set_owner_pos(pos);
                        // caughtEntity: the bottom of its box now; gone, the bobber lets go
                        p.set_hooked(en.hook.map(|h| {
                            t.get(h)
                                .and_then(|he| {
                                    he.size().map(|(_, height)| {
                                        HookedEntity::new(he.drawn_position(), height)
                                    })
                                })
                                .unwrap_or(HookedEntity::removed())
                        }));
                    }
                    projectile::tick_projectile(p, Side::Client, world);
                    if p.hooked().is_none() {
                        en.hook = None;
                    }
                    if p.removed() {
                        discards.push(id);
                        return false;
                    }
                }
                State::Drop(d) => {
                    drop::tick_drop(d, Side::Client, world);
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
fn spawned(e: &ghast_entity::Entity, packet_vel: [f64; 3]) -> Option<State> {
    let ty = e.entity_type();
    let pos = e.position();
    let seed = i64::from(e.id());
    let applies = match ty {
        EntityType::LegacyObject(o) => !data_reset(o) && e.data() > 0,
        _ => false,
    };
    Some(match kind_of(ty)? {
        State::Projectile(k) => {
            let k = k.kind();
            // Only a hurting projectile's constructor reads the motion (its acceleration).
            let mut p = Projectile::new(k, pos, packet_vel).with_random_seed(seed);
            p.set_vel([0.0; 3]);
            p.set_rotation(e.yaw(), e.pitch());
            if applies {
                p.set_velocity_client(packet_vel);
            }
            State::Projectile(p)
        }
        State::Drop(k) => {
            let k = k.kind();
            let mut d = Drop::new(k, pos, e.velocity())
                .with_id(e.id())
                .with_random_seed(seed);
            if k == DropKind::FallingBlock {
                // FallingBlockEntity: the block from the data (id | meta << 12), the position
                // raised by half the missing height.
                let raw = e.data() & 0xFFFF;
                let block = ghast_data::v1_12::BlockState::from_raw_vanilla(
                    (((raw & 4095) as u16) << 4) | ((raw >> 12) & 15) as u16,
                );
                d = Drop::new(
                    k,
                    [
                        pos[0],
                        pos[1] + f64::from((1.0f32 - 0.98f32) / 2.0f32),
                        pos[2],
                    ],
                    [0.0; 3],
                )
                .with_id(e.id())
                .with_random_seed(seed)
                .with_block(block);
            } else if applies {
                d.set_vel(packet_vel);
            }
            State::Drop(d)
        }
    })
}
