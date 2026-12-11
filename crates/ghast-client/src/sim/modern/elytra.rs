//! Modern versions: item uses that move the player (use effects, the riptide release), the
//! inventory-derived inputs of gliding and rockets, and the rain that wets the player.

use super::*;

impl ModernSim {
    /// The other entities the riptide spin can touch this tick (`LivingEntity.checkAutoSpinAttack`
    /// through `Level.getEntities`: every entity of a loaded column but spectators), each with
    /// its box when the player ticks, near enough for any move of this tick. Only while the
    /// spin counter runs and with entity tracking.
    #[cold]
    #[inline(never)]
    pub(super) fn spin_contacts(&mut self) {
        let others = &mut self.around.others;
        others.clear();
        let Some(t) = self.entities.as_ref() else {
            return;
        };
        let p = &self.player;
        // Farther than the travel of one tick can reach (the physics tests the swept box).
        let reach = |v: f64| v.abs() + 3.0;
        let (rx, ry, rz) = (reach(p.vel[0]), reach(p.vel[1]), reach(p.vel[2]));
        let parked = self.parked.as_ref();
        let own = self.own.id;
        for e in t.iter() {
            if e.id() == own {
                continue;
            }
            let Some((_, b)) = Parked::of(parked, e).or_else(|| entity_box(e)) else {
                continue;
            };
            if b[3] < p.bb.min_x - rx
                || b[0] > p.bb.max_x + rx
                || b[4] < p.bb.min_y - ry
                || b[1] > p.bb.max_y + ry
                || b[5] < p.bb.min_z - rz
                || b[2] > p.bb.max_z + rz
            {
                continue;
            }
            if !t.is_ticking(e) || t.is_spectator(e) {
                continue;
            }
            let living = super::entity::entity_type(e).is_some_and(|t| t.is_living());
            others.push(modern::OtherEntity::new(aabb(b), living));
        }
    }

    /// The `use_effects` of the stack in use (`LivingEntity.getUseItem`), set by the engine
    /// each tick from `super::inv::item_use`; the component default without one.
    pub(super) fn use_effects(&self) -> modern::UseEffects {
        self.use_effects.map_or_else(
            modern::UseEffects::default,
            |(can_sprint, speed_multiplier)| modern::UseEffects {
                can_sprint,
                speed_multiplier,
            },
        )
    }

    #[cfg(all(test, feature = "v1_8", feature = "v1_16_5"))]
    pub(crate) fn use_effects_now(&self) -> Option<(bool, f32)> {
        self.use_effects
    }

    /// `Entity.isPassenger` of the player: it rides a vehicle the sim models (boats, minecarts,
    /// mounts), or, with entity tracking, the tracker's own entry rides any entity
    /// (`set_passengers`, which vanilla applies only to an entity it knows). Without entity
    /// tracking a vehicle without modelled physics is not known (the vehicles-only tracker
    /// keeps only vehicles the sim can ride).
    pub(super) fn passenger(&self) -> bool {
        self.riding.is_some()
            || self
                .entities
                .as_ref()
                .and_then(|t| t.me())
                .is_some_and(|me| me.vehicle().is_some())
    }

    /// The inventory-derived inputs of `ext` (see [`Sim::pre_tick`]): kept out of line, they
    /// matter only on jump presses and while rockets are attached.
    #[cold]
    #[inline(never)]
    pub(super) fn ext_inputs(&mut self, inv: &ghast_inventory::Inventory, controls: Controls) {
        // The glider is read only when a glide starts (a jump press in the air).
        if controls.jump {
            self.ext.glider = glider_equipped(inv);
            self.ext_active |= self.ext.glider;
        }
        // Entity.getHandHoldingItemAngle(FIREWORK_ROCKET): the main arm, or the other one when
        // only the off hand holds a rocket. Read only while rockets are attached.
        if self.ext.rocket_count() > 0 {
            let rocket = |s: Option<&ghast_inventory::Stack>| {
                s.is_some_and(|s| super::inv::item_name(s.id()) == Some("firework_rocket"))
            };
            let off_only = rocket(inv.offhand()) && !rocket(inv.held());
            self.ext.rocket_arm_left = self.own.main_arm_left != off_only;
        }
    }

    /// `isInWaterOrRain` with the level's rain (biome precipitation is not known: every biome
    /// counts as rainy).
    /// `Entity.isInWaterOrRain`. `Level.isRainingAt` per position (feet and head): rain level
    /// above 0.2, the biome rains there (`Biome.getPrecipitationAt`; an unknown biome counts as
    /// raining: biomes are kept only once a riptide trident was held, or with
    /// `WorldConfig::biomes`), and nothing above blocks motion or holds fluid (the sky check
    /// of the physics; sky light itself is not modelled).
    pub(super) fn wet(&self) -> bool {
        let p = &self.player;
        let (bx, bz) = (p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        let view = self.world.view(bx, bz);
        let raining = self.rain_level > 0.2;
        if p.touching_water || !raining {
            return modern::in_water_or_rain::<Rules, _>(p, &view, raining);
        }
        let rains = |y: f64| {
            self.world
                .precipitation_at(bx, y.floor() as i32, bz)
                .is_none_or(|r| r == ghast_world::climate::Precipitation::Rain)
        };
        // in_water_or_rain looks at the feet and the head block: keep only the raining ones.
        let mut q = *p;
        match (rains(p.pos[1]), rains(p.bb.max_y)) {
            (false, false) => return false,
            (true, true) => {}
            (true, false) => q.bb.max_y = q.pos[1],
            (false, true) => q.pos[1] = q.bb.max_y,
        }
        modern::in_water_or_rain::<Rules, _>(&q, &view, true)
    }

    /// `releaseUsingItem` → the item's `releaseUsing` on the client; returns its answer (`true`:
    /// the stack's `use_cooldown` starts). `TridentItem` with riptide: the launch, before the
    /// tick, along the tick's look (the mouse turned before the key handling); without riptide
    /// the client answers `false` (the throw is the server's). `BowItem`: ammunition (or
    /// creative) and a draw of at least 3 ticks (power 0.1). `CrossbowItem`: charged (the
    /// server's stack) and drawn for the whole charge. `SpyglassItem`: always.
    pub(super) fn release_use(
        &mut self,
        inv: &ghast_inventory::Inventory,
        (off, id, ticks): (bool, u16, u32),
        look: (f32, f32),
        creative: bool,
    ) -> bool {
        let stack = if off { inv.offhand() } else { inv.held() };
        let Some(s) = stack.filter(|s| i64::from(s.id()) == i64::from(id)) else {
            return false;
        };
        match super::inv::item_name(s.id()) {
            Some("trident") => {}
            Some("bow") => return ticks >= 3 && (creative || super::air::ammunition(inv, false)),
            Some("crossbow") => {
                return super::air::charged(s)
                    && super::air::crossbow_charge_ticks(inv, s).is_some_and(|t| ticks >= t);
            }
            Some("spyglass") => return true,
            _ => return false,
        }
        let strength = self.riptide[usize::from(off)];
        if ticks < 10 || strength <= 0.0 || super::inv::next_damage_will_break(s) {
            return false;
        }
        // TridentItem.releaseUsing: never as a passenger (`isPassenger`: any vehicle).
        if self.passenger() {
            return false;
        }
        let (yaw, pitch) = (self.player.yaw, self.player.pitch);
        self.player.yaw = look.0;
        self.player.pitch = look.1;
        if !self.wet() {
            self.player.yaw = yaw;
            self.player.pitch = pitch;
            return false;
        }
        // The ground launch's move up collides with the entities over the player (boats,
        // rafts, shulkers) as they are before the tick (with entity tracking).
        let mut launch = Vec::new();
        if self.player.on_ground && (self.entities.is_some() || self.parked.is_some()) {
            collect_colliders(
                self.entities.as_ref(),
                self.parked.as_ref(),
                &self.player,
                None,
                &mut launch,
                &mut Vec::new(),
                &self.own.mounts,
            );
        }
        let p = &mut self.player;
        let view = self
            .world
            .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        let around = modern::Surroundings::new().with_entities(&launch);
        modern::riptide_in::<Rules, _>(p, &mut self.ext, &around, &view, strength);
        self.ext_active = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `TridentItem.releaseUsing` refuses a riptide launch to a passenger of any vehicle
    /// (`isPassenger`), also one the sim does not ride (a cow put under the player by the
    /// server): with entity tracking the passenger list tells it.
    #[test]
    fn passenger_of_an_unmodelled_vehicle() {
        use super::super::proto::play::clientbound as cb;
        use bytes::BufMut;
        use ghast_protocol::codec::McWrite;
        let mut s = ModernSim::test_overworld();
        s.set_entities(crate::client::entity_config(
            crate::Interests::ENTITIES,
            super::super::GAME.caps(),
        ));
        // The play login of player entity 7 in the overworld (the tracker's own entry).
        let game = super::super::GAME;
        let mut b = bytes::BytesMut::new();
        b.put_i32(7);
        b.put_u8(0);
        b.put_varint(1);
        b.put_string("minecraft:overworld").unwrap();
        b.put_varint(20);
        b.put_varint(12);
        b.put_varint(12);
        b.put_u8(0);
        b.put_u8(1);
        b.put_u8(0);
        b.put_varint(0);
        b.put_string("minecraft:overworld").unwrap();
        // 26.4 dropped the hashed seed and the debug flag.
        let old_spawn_info = game.protocol() < 778;
        if old_spawn_info {
            b.put_i64(0);
        }
        if game == crate::GameVersion::V26_1 || game == crate::GameVersion::V26_2 {
            b.put_i8(0);
            b.put_u8(0xFF);
        } else {
            b.put_varint(0);
            b.put_varint(-1);
        }
        if old_spawn_info {
            b.put_u8(0);
        }
        b.put_u8(0);
        b.put_u8(0);
        b.put_varint(0);
        b.put_varint(63);
        b.put_u8(0);
        if game != crate::GameVersion::V26_1 {
            b.put_u8(0);
        }
        s.world_packet(&RawPacket::new(cb::id::LOGIN, b.freeze()))
            .unwrap();
        assert_eq!(s.own.id, 7);
        let cow = RawPacket::from_packet(&cb::SpawnEntity {
            entity_id: 20,
            object_uuid: uuid::Uuid::from_u64_pair(0x0063_6f77, 20),
            r#type: i32::from(super::super::data::entity_by_name("cow").unwrap().id),
            x: 0.5,
            y: 64.0,
            z: 0.5,
            velocity: ghast_protocol::types::LpVec3::ZERO,
            pitch: 0,
            yaw: 0,
            head_pitch: 0,
            object_data: 0,
        })
        .unwrap();
        s.world_packet(&cow).unwrap();
        assert!(!s.passenger());
        let ride = |passengers: Vec<i32>| {
            RawPacket::from_packet(&cb::SetPassengers {
                entity_id: 20,
                passengers,
            })
            .unwrap()
        };
        s.world_packet(&ride(vec![7])).unwrap();
        assert!(s.riding.is_none(), "a cow is not ridden by the sim");
        assert!(s.passenger());
        s.world_packet(&ride(vec![])).unwrap();
        assert!(!s.passenger());
    }
}
