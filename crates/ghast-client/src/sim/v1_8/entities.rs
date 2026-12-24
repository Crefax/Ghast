//! 1.8.9: our own entity's data (the flags byte movement reads) and the boats that are solid
//! for the walking player.

use super::*;

/// A boat (spawn-object type 1): the only 1.8 entity whose `getBox` is not null.
fn is_boat(e: &ghast_entity::Entity) -> bool {
    e.entity_type() == ghast_entity::EntityType::LegacyObject(1)
}

impl Sim18 {
    /// After the tracker applied an entity packet: follows the tracked boats.
    #[inline]
    pub(super) fn boats_packet(&mut self, raw: &RawPacket) {
        use ghast_protocol::v1_8::play::clientbound::id;
        let Some(t) = &self.entities else {
            return;
        };
        match raw.id {
            id::SPAWN_ENTITY => {
                let Ok(eid) = ghast_protocol::Reader::new(&raw.body).read_varint() else {
                    return;
                };
                if t.get(eid).is_some_and(is_boat) && !self.boats.contains(&eid) {
                    self.boats.push(eid);
                }
            }
            id::ENTITY_DESTROY | id::LOGIN | id::RESPAWN if !self.boats.is_empty() => {
                self.boats.retain(|&eid| t.get(eid).is_some_and(is_boat));
            }
            _ => {}
        }
    }

    /// The tracked boats again (a new tracker).
    pub(super) fn boats_rescan(&mut self) {
        self.boats.clear();
        if let Some(t) = &self.entities {
            self.boats
                .extend(t.iter().filter(|e| is_boat(e)).map(|e| e.id()));
        }
    }

    /// The walking tick next to tracked boats: `World.doesBoxCollide` adds a boat's box
    /// (`getBox`) to every collision query of the player's tick. The boxes are the client's
    /// (drawn) ones as the player ticks: the boats tick after it. Out of line, so the plain tick
    /// stays as it was.
    ///
    /// Not modelled: a boat the server destroyed before this tick still collides in vanilla
    /// (it stays in its chunk's entity list until the world's entity loop reaches it); a boat
    /// in a column the client has not loaded; a boat we have boarded (after we leave it, the
    /// client's own physics moves it, which is not followed here).
    #[cold]
    #[inline(never)]
    pub(super) fn step_beside_boats(&mut self, input: &ghast_physics::TickInput) {
        use ghast_physics::math::{Aabb, BoxOps};
        let p = &self.player;
        // Within reach of any query of the tick: the move (with its step-up and the sneak edge
        // guard's 1-block probe) grown by 0.25, and the water jump-out test.
        let r = [
            p.vel[0].abs() + 3.0,
            p.vel[1].abs() + 3.0,
            p.vel[2].abs() + 3.0,
        ];
        let near = Aabb::new(
            p.bb.min_x - r[0],
            p.bb.min_y - r[1],
            p.bb.min_z - r[2],
            p.bb.max_x + r[0],
            p.bb.max_y + r[1],
            p.bb.max_z + r[2],
        );
        self.boat_boxes.clear();
        if let Some(t) = &self.entities {
            for &eid in &self.boats {
                // A boat we boarded moves by its own physics on the client from then on (its
                // empty flag is clear), which the tracker does not follow: left out.
                if self.boarded.contains(&eid) {
                    continue;
                }
                let Some(b) = t
                    .get(eid)
                    .and_then(ghast_entity::Entity::drawn_bounding_box)
                else {
                    continue;
                };
                let bb = Aabb::new(b[0], b[1], b[2], b[3], b[4], b[5]);
                if bb.intersects(&near) {
                    self.boat_boxes.push(bb);
                }
            }
        }
        if !self.boat_boxes.is_empty()
            && let Some(r) = &mut self.rec
        {
            r.note_once("boats near the player not representable");
        }
        let at = self.player.pos;
        ghast_physics::v1_8::tick_in(
            &mut self.player,
            input,
            &self.world.view(at[0] as i32, at[2] as i32),
            &ghast_physics::v1_8::Options::default(),
            &self.boat_boxes,
            &mut self.packets,
        );
    }

    /// `entity_metadata`: only our own entity's flags byte (index 0) is read. Vanilla's data
    /// watcher writes it into the local player too (`NetHandlerPlayClient.handleEntityMetadata`):
    /// the sprint bit sets the flag `isSprinting()` reads (`Entity.setFlag(3)`, not
    /// `setSprinting`: the speed modifier stays until the client's own movement update changes
    /// it). Sneaking is the input's on the 1.8 client (`isSneaking()`), the other bits are not
    /// read by movement.
    pub(super) fn own_metadata(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::defs::p47::types::EntityMetadataValue as V;
        use ghast_protocol::v1_8::play::clientbound as cb;
        let Some(own) = self.own_id else {
            return Ok(());
        };
        let id = ghast_protocol::Reader::new(&raw.body).read_varint()?;
        if let Some(r) = self.ride.as_deref_mut()
            && r.id == id
            && let Seat18::Mount(m) = &mut r.seat
        {
            // The mount's entity data index 16: horse flags (int), pig saddle (byte).
            let p: cb::EntityMetadata = raw.decode_as()?;
            for e in &p.metadata {
                match (e.key, &e.value) {
                    (16, V::Int(f)) => m.set_flags(*f),
                    (16, V::Byte(b)) => m.set_flags(i32::from(*b)),
                    _ => {}
                }
            }
            return Ok(());
        }
        if id != own {
            return Ok(());
        }
        let p: cb::EntityMetadata = raw.decode_as()?;
        for e in &p.metadata {
            // PlayerEntity.setAbsorption: index 17.
            if let (17, V::Float(a)) = (e.key, &e.value) {
                self.absorption = *a;
                self.absorption_dirty = true;
            }
            // Entity air (index 1).
            if let (1, V::Short(a)) = (e.key, &e.value) {
                self.air = Some(i32::from(*a));
            }
            if let (0, V::Byte(b)) = (e.key, &e.value) {
                let flags = *b as u8;
                self.server_flags = Some(flags);
                self.player.sprinting = flags & 0x08 != 0;
                if let Some(r) = &mut self.rec {
                    r.note("own entity flags not representable");
                }
            }
        }
        Ok(())
    }
}
