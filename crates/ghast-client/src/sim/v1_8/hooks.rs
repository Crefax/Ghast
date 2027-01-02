//! 1.8.9: the `WorldView` and `Sim` implementations — every entry point the engine calls,
//! including the world packets and the player's tick.

use super::*;

/// `WorldView::state_query` of 1.8.9: the version's block facts of a raw state.
fn state_query_1_8(raw: u32, _: &crate::hands::Mining) -> Option<BlockQuery> {
    let s = ghast_data::v1_8::BlockState::from_raw(u16::try_from(raw).ok()?)?;
    let b = s.block();
    let info = b.info();
    Some(BlockQuery {
        exact: Some(crate::hands::ExactDig::V1_8),
        air: s.is_air(),
        water: matches!(b.id(), 8 | 9),
        block: u16::from(b.id()),
        hardness: info.hardness.unwrap_or(-1.0),
        dig_material: info.material,
        harvest_tools: info.harvest_tools,
        selection: None,
        stairs: None,
        activates: ACTIVATED_1_8.contains(&b.id()),
    })
}

impl WorldView for Sim18 {
    world_view_forwards!(age: ticks_alive);
    legacy_world_reads!(data: ghast_data::v1_8, column_biomes_and_light);

    fn column(&self, chunk_x: i32, chunk_z: i32) -> Option<&ghast_world::Column> {
        self.world.column(chunk_x, chunk_z)
    }

    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.world.block_state(x, y, z).map(|s| u32::from(s.raw()))
    }

    fn block_query(&self, x: i32, y: i32, z: i32) -> Option<BlockQuery> {
        let s = self.world.block_state(x, y, z)?;
        let b = s.block();
        let info = b.info();
        let ray = ray_1_8(&self.world, s, x, y, z);
        Some(BlockQuery {
            exact: Some(crate::hands::ExactDig::V1_8),
            air: s.is_air(),
            water: matches!(b.id(), 8 | 9),
            block: u16::from(b.id()),
            hardness: info.hardness.unwrap_or(-1.0),
            dig_material: info.material,
            harvest_tools: info.harvest_tools,
            selection: ray.0,
            stairs: ray.1,
            activates: ACTIVATED_1_8.contains(&b.id()),
        })
    }

    fn state_query(&self, raw: u32) -> Option<BlockQuery> {
        state_query_1_8(raw, &crate::hands::Mining::default())
    }

    fn dig_snapshot(&self, factors: crate::hands::DigFactors) -> Option<crate::hands::DigSnapshot> {
        Some(crate::hands::DigSnapshot::new(
            state_query_1_8,
            crate::hands::Mining::default(),
            factors,
        ))
    }

    fn crosshair(
        &self,
        eyes: Vec3,
        (yaw, pitch): (f32, f32),
        _look: Vec3,
        reach: f64,
    ) -> Option<crate::BlockHit> {
        // The oracle-verified 1.8 pick (ghast_physics::pick::v1_8: vanilla's ray shapes,
        // Entity.rayTrace with the float look vector).
        use ghast_physics::pick::v1_8 as pick;
        let eye = [eyes.x, eyes.y, eyes.z];
        let hit = pick::pick(&self.world, eye, pick::look_vector(yaw, pitch), reach)?;
        block_hit(&hit, eye)
    }
}

impl Sim for Sim18 {
    fn crosshair_target(&self, q: &PickQuery<'_>) -> Crosshair {
        // The oracle-verified GameRenderer.updateTargetedEntity: block ray at the game
        // mode's reach, then the entity ray.
        use ghast_physics::pick::v1_8 as pick;
        let eye = [q.eyes.x, q.eyes.y, q.eyes.z];
        let look = pick::look_vector(q.rotation.0, q.rotation.1);
        if q.entities.is_empty() {
            // pick_target without entities is its block pick (`target` returns it as is).
            let reach = if q.creative {
                pick::CREATIVE_REACH
            } else {
                pick::REACH
            };
            return Crosshair::Block(
                pick::pick(&self.world, eye, look, reach).and_then(|h| block_hit(&h, eye)),
            );
        }
        let t = pick::pick_target(&self.world, eye, look, q.creative, &q.player_bb, q.entities);
        legacy_crosshair(t, eye)
    }

    fn world_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        {
            use ghast_protocol::v1_8::play::clientbound::id;
            self.session.note(raw, id::LOGIN, id::RESPAWN);
        }
        if self.rec.is_some() {
            self.record_world(raw)?;
        }
        if let Some(t) = &mut self.entities
            && t.wants(raw.id)
        {
            t.apply(raw)?;
            self.boats_packet(raw);
        }
        // After the tracker (entity data too, which a tracker without metadata skips).
        if self.nonliving.is_some() {
            self.nonliving_packet(raw)?;
        }
        use ghast_protocol::v1_8::play::clientbound as cb;
        if self.entities.is_some()
            && (raw.id == cb::id::SPAWN_ENTITY
                || (self.fishing.active() && raw.id == cb::id::NAMED_SOUND_EFFECT))
        {
            self.fishing_packet(raw)?;
        }
        if self.entities.is_some()
            && (raw.id == cb::id::SPAWN_ENTITY_LIVING
                || (!self.watched.is_empty()
                    && matches!(
                        raw.id,
                        cb::id::ENTITY_TELEPORT
                            | cb::id::REL_ENTITY_MOVE
                            | cb::id::ENTITY_MOVE_LOOK
                            | cb::id::ENTITY_LOOK
                            | cb::id::ENTITY
                            | cb::id::ENTITY_HEAD_ROTATION
                            | cb::id::ENTITY_METADATA
                            | cb::id::ENTITY_DESTROY
                    )))
        {
            self.watched_packet(raw)?;
        }
        if self.entities.is_some()
            && (raw.id == cb::id::ATTACH_ENTITY
                || (self.ride.is_some()
                    && matches!(
                        raw.id,
                        cb::id::ENTITY_TELEPORT
                            | cb::id::REL_ENTITY_MOVE
                            | cb::id::ENTITY_MOVE_LOOK
                            | cb::id::ENTITY_LOOK
                            | cb::id::ENTITY
                            | cb::id::ENTITY_VELOCITY
                            | cb::id::ENTITY_HEAD_ROTATION
                            | cb::id::ENTITY_DESTROY
                    )))
        {
            return self.vehicle_packet(raw);
        }
        let w = &mut self.world;
        match raw.id {
            cb::id::LOGIN => {
                self.ride = None;
                self.watched.clear();
                self.pistons.clear();
                let p: cb::Login = raw.decode_as()?;
                self.own_id = Some(p.entity_id);
                w.apply_login(&p);
                // A new client world: the tracker has seen every entity of it.
                self.tracker_late = false;
                self.boarded.clear();
                self.world_replaced();
            }
            cb::id::ENTITY_METADATA => return self.own_metadata(raw),
            cb::id::RESPAWN => {
                self.ride = None;
                self.watched.clear();
                self.pistons.clear();
                if w.apply_respawn(&raw.decode_as()?) == ghast_world::Applied::Changed {
                    // Another dimension: a new client world.
                    self.tracker_late = false;
                    self.boarded.clear();
                }
                self.world_replaced();
            }
            cb::id::MAP_CHUNK => {
                let p: cb::MapChunk = raw.decode_as()?;
                // A full chunk (or an unload) replaces the column and its block entities.
                if p.ground_up && !self.pistons.is_empty() {
                    self.pistons.chunk_replaced(p.x, p.z);
                }
                let r = w.apply_map_chunk(&p);
                self.columns_loaded(std::iter::once((p.x, p.z)));
                r?;
            }
            cb::id::MAP_CHUNK_BULK => {
                let p: cb::MapChunkBulk = raw.decode_as()?;
                if !self.pistons.is_empty() {
                    for m in &p.meta {
                        self.pistons.chunk_replaced(m.x, m.z);
                    }
                }
                let r = w.apply_map_chunk_bulk(&p);
                self.columns_loaded(p.meta.iter().map(|m| (m.x, m.z)));
                r?;
            }
            cb::id::BLOCK_CHANGE => {
                let p: cb::BlockChange = raw.decode_as()?;
                let new_head = p.r#type >> 4 == 34;
                if new_head || self.heads_center.is_some() {
                    let l = p.location;
                    let old = w.block_state(l.x, l.y, l.z);
                    self.head_change(l.x, l.y, l.z, old, new_head);
                }
                let w = &mut self.world;
                self.updates.push(p.location, p.r#type as u32);
                w.apply_block_change(&p);
                self.prune_pistons();
            }
            cb::id::BLOCK_ACTION => return self.block_action(raw),
            cb::id::MULTI_BLOCK_CHANGE => {
                let p: cb::MultiBlockChange = raw.decode_as()?;
                for r in &p.records {
                    // (any chunk the server names: one out of reach is not loaded)
                    let x = p.chunk_x.wrapping_mul(16) + i32::from(r.horizontal_pos >> 4);
                    let z = p.chunk_z.wrapping_mul(16) + i32::from(r.horizontal_pos & 15);
                    let new_head = r.block_id >> 4 == 34;
                    if new_head || self.heads_center.is_some() {
                        let old = self.world.block_state(x, i32::from(r.y), z);
                        self.head_change(x, i32::from(r.y), z, old, new_head);
                    }
                    self.updates
                        .push(BlockPos::new(x, i32::from(r.y), z), r.block_id as u32);
                }
                let w = &mut self.world;
                w.apply_multi_block_change(&p);
                self.prune_pistons();
            }
            cb::id::EXPLOSION => {
                w.apply_explosion(&raw.decode_as()?);
                self.prune_pistons();
            }
            cb::id::WORLD_BORDER => {
                w.apply_world_border(&raw.decode_as()?);
            }
            cb::id::UPDATE_SIGN if self.block_entities => {
                w.apply_update_sign(&raw.decode_as()?);
            }
            cb::id::TILE_ENTITY_DATA if self.block_entities => {
                w.apply_tile_entity_data(&raw.decode_as()?);
            }
            _ => {}
        }
        Ok(())
    }

    fn reset_player(&mut self) {
        if let Some(r) = &mut self.rec {
            r.new_player();
        }
        // A fresh ClientPlayerEntity: at the origin, lastReported* zero; abilities and food are
        // re-sent by the server.
        let abilities = self.player.abilities;
        let food = self.player.food_level;
        self.player = ghast_physics::v1_8::PlayerState::new([0.0; 3], 0.0, 0.0);
        self.piston_uncertain_at = None;
        self.pistons.forget_shared_bounds();
        self.player.abilities = abilities;
        self.player.food_level = food;
        self.ride = None;
        self.server_flags = None;
        self.absorption_dirty |= self.absorption != 0.0;
        self.absorption = 0.0;
        self.air = None;
        self.asleep = false;
    }

    fn respawn_player(&mut self, _keep: u8) {
        // MinecraftClient.setDimensionAndSpawn: the new player gets all of the old one's entity
        // data (`writeUpdatedEntries`: the flags byte with the sprint bit, the absorption) and
        // nothing else. Its last sent sneak / sprint states start false, so a held sneak or a
        // kept sprint flag is sent again; the flag comes without the sprint modifier (oracle
        // `respawn_sprinting`), and its hunger starts at the default 20 until the server's
        // health update (`respawn_hungry_sprinting`).
        let sprinting = self.player.sprinting;
        let kept = (self.server_flags, self.absorption, self.absorption_dirty);
        self.reset_player();
        self.player.sprinting = sprinting;
        self.player.food_level = 20;
        (self.server_flags, self.absorption, self.absorption_dirty) = kept;
    }

    fn mount_rules(&self, entity_id: i32) -> Option<ghast_inventory::MountRules> {
        // HorseScreenHandler: the saddle slot always takes a saddle; the armor slot horse armor
        // when the horse type (entity data 19) is 0.
        use ghast_inventory::{MountArmor, MountRules};
        let t = self.entities.as_ref()?;
        let e = t.get(entity_id)?;
        if ghast_entity::v1_8::info(e.entity_type())?.name != "EntityHorse" || !t.config().metadata
        {
            return None;
        }
        let horse = e.metadata().byte(19).unwrap_or(0) == 0;
        let armor = if horse {
            MountArmor::HorseArmor
        } else {
            MountArmor::None
        };
        Some(MountRules::new(true, armor))
    }

    fn mount_jump(&self) -> Option<crate::common::MountJump> {
        match self.ride.as_deref()?.seat {
            Seat18::Mount(_) => Some(crate::common::MountJump {
                bar: self.jump_bar.strength,
                ticks: self.jump_bar.counter,
                dash_cooldown: 0,
            }),
            _ => None,
        }
    }

    /// 1.8 picks with the head yaw ([`Capabilities::pick_head_yaw`]): keep it without a check.
    ///
    /// [`Capabilities::pick_head_yaw`]: crate::version::Capabilities::pick_head_yaw
    #[inline(always)]
    fn keeps_head_yaw(&self) -> bool {
        true
    }

    fn vehicle(&self) -> Option<crate::common::Vehicle> {
        let r = self.ride.as_deref()?;
        let b = match &r.seat {
            Seat18::Boat(b) => b,
            Seat18::Mount(m) => {
                return Some(crate::common::Vehicle {
                    entity_id: r.id,
                    pos: Vec3::new(m.pos[0], m.pos[1], m.pos[2]),
                    yaw: m.yaw,
                    pitch: m.pitch,
                    on_ground: m.on_ground,
                    controlled: false,
                });
            }
            Seat18::Cart(c) => {
                return Some(crate::common::Vehicle {
                    entity_id: r.id,
                    pos: Vec3::new(c.pos[0], c.pos[1], c.pos[2]),
                    yaw: c.yaw,
                    pitch: c.pitch,
                    on_ground: false,
                    controlled: false,
                });
            }
        };
        Some(crate::common::Vehicle {
            entity_id: r.id,
            pos: Vec3::new(b.pos[0], b.pos[1], b.pos[2]),
            yaw: b.yaw,
            pitch: b.pitch,
            on_ground: b.on_ground,
            controlled: true,
        })
    }

    fn teleport(&mut self, pose: &mut Pose, t: &Teleport) {
        use crate::common::teleport_flags as fl;
        let rel = [
            t.flags & fl::X != 0,
            t.flags & fl::Y != 0,
            t.flags & fl::Z != 0,
            t.flags & fl::YAW != 0,
            t.flags & fl::PITCH != 0,
        ];
        // The engine keeps the look (its rotation may have moved it since the last tick).
        self.player.yaw = pose.yaw;
        self.player.pitch = pose.pitch;
        let _reply = self
            .player
            .apply_teleport([t.x, t.y, t.z], t.yaw, t.pitch, rel);
        if self.asleep {
            // updatePositionAndAngles with the sleeping bounds
            let [x, y, z] = self.player.pos;
            self.player.bb = ghast_physics::v1_8::sleeping_box_at(x, y, z);
        }
        if let Some(r) = &mut self.rec {
            let p = &self.player;
            r.teleport(
                [t.x, t.y, t.z],
                t.yaw,
                t.pitch,
                t.flags,
                t.teleport_id,
                [p.pos[0], p.bb.min_y, p.pos[2]],
                p.yaw,
                p.pitch,
            );
        }
        sync_pose(pose, &self.player);
    }

    fn abilities(&mut self, a: Abilities) {
        let a = ghast_physics::Abilities {
            invulnerable: a.flags & 1 != 0,
            flying: a.flags & 2 != 0,
            allow_flying: a.flags & 4 != 0,
            creative: a.flags & 8 != 0,
            fly_speed: a.flying_speed,
            walk_speed: a.walking_speed,
        };
        if let Some(r) = &mut self.rec {
            r.abilities(&a);
        }
        self.player.apply_abilities(a);
    }

    fn sleep_at(&mut self, pose: &mut Pose, bed: ghast_protocol::BlockPos) {
        // trySleep: setBounds(0.2, 0.2), the facing's offsets, updatePosition (the sleeping
        // box), velocity zeroed
        let meta = self
            .world
            .block_state(bed.x, bed.y, bed.z)
            .filter(|s| s.block().id() == 26)
            .map(|s| s.meta());
        let [x, y, z] = super::legacy_bed_position(bed, meta, false);
        self.player.pos = [x, y, z];
        self.player.bb = ghast_physics::v1_8::sleeping_box_at(x, y, z);
        self.player.vel = [0.0; 3];
        self.asleep = true;
        pose.pos = Vec3::new(x, y, z);
    }

    fn wake_up(&mut self) {
        self.wake_up_legacy();
    }

    fn eye_height(&self) -> Option<f64> {
        // getEyeHeight: 0.2 asleep (the sleep screen holds the sneak key: never sneaking)
        self.asleep.then_some(f64::from(0.2f32))
    }

    fn awake_eye_height(&self) -> Option<f64> {
        None
    }

    fn food(&mut self, food: i32) {
        self.player.food_level = food;
    }

    fn eat(&mut self, points: i32) {
        // FoodStats.addStats: min(food + points, 20)
        self.player.food_level = (self.player.food_level + points).min(20);
    }

    fn velocity(&mut self, v: Vec3, add: bool) {
        if let Some(r) = &mut self.rec {
            if add {
                r.note("explosion push not representable");
            } else {
                r.velocity([
                    (v.x * 8000.0).round() as i32,
                    (v.y * 8000.0).round() as i32,
                    (v.z * 8000.0).round() as i32,
                ]);
            }
        }
        let p = &mut self.player;
        if add {
            p.vel[0] += v.x;
            p.vel[1] += v.y;
            p.vel[2] += v.z;
        } else {
            p.vel = [v.x, v.y, v.z];
        }
    }

    fn movement_speed(&mut self, base: f64, modifiers: &[(u128, f64, u8)]) {
        if let Some(r) = &mut self.rec {
            r.speed_attribute(base, modifiers);
        }
        self.player.apply_speed_attribute(base, modifiers);
    }

    fn status_effects(&mut self, effects: &std::collections::BTreeMap<i32, i16>) {
        if let Some(r) = &mut self.rec {
            r.effects(effects);
        }
        let e = &mut self.player.effects;
        e.jump_boost = effects.get(&8).map(|a| i32::from(*a));
        e.blindness = effects.contains_key(&15);
    }

    fn boots(&mut self, depth_strider: u8, _soul_speed: u8) {
        // Soul speed does not exist in 1.8.
        self.player.depth_strider = depth_strider;
    }

    fn spectator(&mut self, on: bool) {
        self.player.spectator = on;
    }

    fn look_away(&mut self, sinks: bool) -> crate::sim::LookedAway {
        let p = &mut self.player;
        let before = crate::sim::LookedAway {
            fly_speed: p.abilities.fly_speed,
            pos: p.sent.pos,
            yaw: p.sent.yaw,
            pitch: p.sent.pitch,
            on_ground: false,
            horizontal_collision: false,
            ticks_since_pos: p.sent.ticks_since_pos,
        };
        if sinks && p.abilities.flying {
            p.abilities.fly_speed = 0.0;
        }
        before
    }

    fn look_back(&mut self, before: crate::sim::LookedAway) {
        let p = &mut self.player;
        p.abilities.fly_speed = before.fly_speed;
        p.sent.pos = before.pos;
        p.sent.yaw = before.yaw;
        p.sent.pitch = before.pitch;
        p.sent.ticks_since_pos = before.ticks_since_pos;
    }

    fn v1_8_player(&self) -> Option<&ghast_physics::v1_8::PlayerState> {
        Some(&self.player)
    }

    fn air_supply(&self) -> Option<i32> {
        self.air
    }

    fn set_flying(&mut self, flying: bool, out: &mut Vec<Outbound>) {
        let a = &mut self.player.abilities;
        if a.flying == flying || (flying && !a.allow_flying) {
            return;
        }
        a.flying = flying;
        let a = *a;
        if let Some(r) = &mut self.rec {
            r.abilities(&a);
        }
        out.push(Outbound::Abilities {
            flags: abilities_flags(&a),
            flying_speed: a.fly_speed,
            walking_speed: a.walk_speed,
        });
    }

    fn collect_block_updates(&mut self, on: bool) {
        self.updates.on = on;
        if !on {
            self.updates.list.clear();
        }
    }

    fn drain_block_updates(&mut self, out: &mut Vec<(BlockPos, u32)>) -> usize {
        out.append(&mut self.updates.list);
        std::mem::take(&mut self.updates.dropped)
    }

    fn world_packet_ids(&self) -> Vec<i32> {
        let mut ids: Vec<i32> = self.world.packet_ids().collect();
        // Our own entity data (the flags byte), decoded only when it is ours.
        ids.push(ghast_protocol::v1_8::play::clientbound::id::ENTITY_METADATA);
        // Pistons: the client moves the blocks itself.
        ids.push(ghast_protocol::v1_8::play::clientbound::id::BLOCK_ACTION);
        ids
    }

    #[cfg(all(test, ghast_modern, feature = "v1_8", feature = "v1_16_5"))]
    fn test_set_own_id(&mut self, id: i32) {
        self.own_id = Some(id);
    }

    fn attack_hurts(&self, e: &ghast_entity::Entity) -> bool {
        use ghast_entity::EntityType as T;
        // 1.8.9 `damage` on the client: `OtherClientPlayerEntity` always, boats and minecarts
        // (`world.isClient` → true), the end crystal, the ghast fireball (an attacker given).
        // LivingEntity is false on the client; paintings / item frames are skipped by
        // `handleAttack`; small fireballs and wither skulls are never damaged.
        match e.entity_type() {
            T::Player => true,
            T::LegacyObject(t) => matches!(t, 1 | 10 | 51 | 63),
            _ => false,
        }
    }

    fn attack_slow(&mut self, target: i32, yaw: f32, knockback: i32, sprint_bonus: bool) {
        let p = &mut self.player;
        if super::attack_knockback_applies(knockback, p.sprinting, sprint_bonus) {
            // The target's addVelocity (the client view moves a boat by it).
            if let Some(t) = &mut self.entities {
                let k = (knockback + i32::from(p.sprinting && sprint_bonus)) as f32;
                let r = yaw * std::f32::consts::PI / 180.0;
                t.add_velocity(
                    target,
                    [
                        f64::from(-ghast_physics::math::sin(r) * k * 0.5),
                        0.1,
                        f64::from(ghast_physics::math::cos(r) * k * 0.5),
                    ],
                );
            }
            p.vel[0] *= 0.6;
            p.vel[2] *= 0.6;
            p.set_sprinting(false);
            if let Some(r) = &mut self.rec {
                r.note("attack slow-down not representable");
            }
        }
    }

    fn sprinting(&self) -> bool {
        self.player.sprinting
    }

    fn server_flags(&self) -> Option<u8> {
        self.server_flags
    }

    #[inline]
    fn take_absorption(&mut self) -> Option<f32> {
        std::mem::take(&mut self.absorption_dirty).then_some(self.absorption)
    }

    fn velocity_now(&self) -> Vec3 {
        let v = self.player.vel;
        Vec3::new(v[0], v[1], v[2])
    }

    fn fishing(&self) -> Option<&crate::fishing::Bobber> {
        self.fishing.bobber()
    }

    #[inline(always)]
    fn fishing_news(&self) -> bool {
        self.fishing.has_events()
    }

    fn drain_fishing(&mut self, out: &mut Vec<crate::fishing::FishingEvent>) {
        self.fishing.drain(out);
    }

    #[inline(always)]
    fn take_filter_dirty(&mut self) -> bool {
        std::mem::take(&mut self.filter_dirty)
    }

    fn entity_config(&self) -> Option<ghast_entity::Config> {
        self.entities.as_ref().map(|t| t.config())
    }

    fn set_entities(&mut self, config: Option<ghast_entity::Config>) {
        if self.entity_config() == config {
            return;
        }
        // A tracker started after the join does not know the entities spawned before.
        self.tracker_late = config.is_some() && self.session.login.is_some();
        self.entities = config.map(|c| {
            let mut t = ghast_entity::v1_8::Tracker::new(c);
            self.session.replay(|r| {
                if let Err(e) = t.apply(r) {
                    log::debug!("entity tracker: session packet 0x{:02x}: {e}", r.id);
                }
            });
            t
        });
        self.boats_rescan();
        // A new tracker starts empty: so do the simulated entities.
        if let Some(n) = &mut self.nonliving {
            n.clear();
        }
        if self.fishing.gone() {
            self.filter_dirty = true;
        }
    }

    fn set_entity_physics(&mut self, on: bool) {
        self.set_nonliving(on);
    }

    /// `World.tickEntities`: the other entities' interpolation steps (what the next tick's
    /// pick sees). Inlined: without a tracker the plain tick pays one test.
    #[inline(always)]
    fn tick_entities(&mut self, pose: &mut Pose) {
        if let Some(t) = &mut self.entities {
            if let Some(n) = &mut self.nonliving {
                Self::nonliving_before_tick(n, t);
            }
            t.tick_client();
            if !self.watched.is_empty() {
                let ridden = self.ride.as_ref().map(|r| r.id);
                tick_watched_mounts(&mut self.watched, t, ridden);
            }
            // Each non-living entity's own client tick (before the block entities).
            if self.nonliving.is_some() {
                self.tick_nonliving();
            }
            if self.fishing.active() {
                self.tick_fishing();
            }
            if self.piston_phase {
                self.tick_piston_phase(pose);
            }
        }
    }

    fn tick_border_outside(&mut self) {
        self.world.advance_time(50);
    }

    fn entities_mut(&mut self) -> Option<&mut ghast_entity::Entities> {
        self.entities.as_mut().map(|t| t.store_mut())
    }

    fn entity_packet_ids(&self) -> Vec<i32> {
        use ghast_protocol::v1_8::play::clientbound as cb;
        // our bobber's bite: the splash sound; the simulated entities read entity data (a
        // dangerous wither skull, the other players' flags) even when the tracker does not
        let fishing: &[i32] = match (self.fishing.active(), self.nonliving.is_some()) {
            (true, true) => &[cb::id::NAMED_SOUND_EFFECT, cb::id::ENTITY_METADATA],
            (true, false) => &[cb::id::NAMED_SOUND_EFFECT],
            (false, true) => &[cb::id::ENTITY_METADATA],
            (false, false) => &[],
        };
        self.entities
            .as_ref()
            .map(|t| t.packet_ids().chain(fishing.iter().copied()).collect())
            .unwrap_or_default()
    }

    fn predict_air(&mut self, x: i32, y: i32, z: i32) {
        self.world
            .set_block_state(x, y, z, ghast_data::v1_8::BlockState::AIR);
    }

    fn place_sent(&mut self, p: &crate::sim::predict::PlaceSent<'_>) -> bool {
        // 1.8.9: the oracle-proven rules (`ghast_data::v1_8::place`); what they do not decide
        // is the server's block update
        let player = self.player.bb;
        let used =
            crate::sim::place18::sent(&mut self.world, &player, p, &mut self.player.food_level);
        log::debug!("place at {:?}: item used {used}", p.pos);
        used
    }

    fn food_level(&self) -> Option<i32> {
        Some(self.player.food_level)
    }

    fn can_destroy(&self, held: &ghast_inventory::Stack, pos: BlockPos) -> bool {
        self.world.block_state(pos.x, pos.y, pos.z).is_none_or(|s| {
            crate::sim::adventure::legacy(held, i32::from(s.block().id()), |n| {
                ghast_data::v1_8::Block::from_name(n).map(|b| i32::from(b.id()))
            })
        })
    }

    fn place_rules(
        &self,
        q: &crate::sim::predict::PlaceQuery<'_>,
    ) -> crate::sim::predict::PlaceRules {
        crate::sim::place18::rules(&self.world, &self.player.bb, q)
    }

    fn air_use(&self, q: &crate::sim::predict::AirQuery<'_>) -> crate::sim::predict::AirAnswer {
        // Some uses trace a ray of their own, which sets shared bounds moving boxes read.
        self.pistons.note_use_ray();
        #[cfg(test)]
        let vaporizes = self.vaporizes || self.world.dimension() == -1;
        #[cfg(not(test))]
        let vaporizes = self.world.dimension() == -1;
        let riding = self.ride.is_some()
            || self
                .entities
                .as_deref()
                .zip(self.own_id)
                .is_some_and(|(t, id)| t.iter().any(|e| e.id() == id && e.vehicle().is_some()));
        crate::sim::use18::air_use(
            &crate::sim::use18::Ctx {
                world: &self.world,
                bb: self.player.bb,
                vaporizes,
                entities: self.entities.as_deref(),
                own_id: self.own_id,
                riding,
            },
            q,
        )
    }

    fn air_use_sent(&mut self, blocks: &[(BlockPos, u32)]) {
        for &(p, raw) in blocks {
            let s = ghast_data::v1_8::BlockState::from_raw_vanilla(raw as u16);
            log::debug!("item use set {} at {p:?}", s.block().name());
            if s.block().id() == 34 {
                let old = self.world.block_state(p.x, p.y, p.z);
                self.head_change(p.x, p.y, p.z, old, true);
            }
            self.world.set_block_state(p.x, p.y, p.z, s);
        }
    }

    #[cfg(test)]
    fn test_air_case(&mut self, case: &serde_json::Value) {
        self.vaporizes = case["ultrawarm"].as_bool().unwrap_or(false);
    }

    #[cfg(test)]
    fn test_tracker_from_join(&mut self) {
        self.tracker_late = false;
    }

    fn place_suppressed(&self, pos: BlockPos, face: crate::common::Face, held: u16) -> bool {
        use ghast_data::v1_8::{Block, BlockState};
        // Anvils and slab items (stone, wooden, red sandstone): not decided.
        const UNDECIDED: &[u16] = &[44, 126, 145, 182];
        let w = &self.world;
        let unit = ghast_data::Aabb {
            min_x: 0.0,
            min_y: 0.0,
            min_z: 0.0,
            max_x: 1.0,
            max_y: 1.0,
            max_z: 1.0,
        };
        crate::sim::predict::legacy_place_suppressed(
            pos,
            face,
            held,
            UNDECIDED,
            |q| w.block_state(q.x, q.y, q.z).map(BlockState::raw),
            |id| {
                u8::try_from(id)
                    .ok()
                    .and_then(Block::from_id)
                    .is_some_and(|b| b.material().replaceable)
            },
            |id| {
                let Some(b) = u8::try_from(id).ok().and_then(Block::from_id) else {
                    return false;
                };
                b.shape_dependency() == ghast_data::ShapeDependency::None
                    && (0..16u8).all(|m| {
                        let s = BlockState::new(b, m);
                        !s.is_registered() || s.shape() == [unit]
                    })
            },
            &self.player.bb,
            // 1.8 keeps no client positions of other entities (interpolation): not decided.
            |_| false,
        )
    }

    #[cfg(test)]
    fn set_player_pos(&mut self, p: Vec3) {
        self.player.set_position(p.x, p.y, p.z);
    }

    fn held_item(&self, id: u16, count: u8, efficiency: u8) -> HeldItem {
        held_item_facts(DataSet::V1_8, id, count, efficiency)
    }

    fn step(
        &mut self,
        pose: &mut Pose,
        controls: Controls,
        using_item: bool,
        entity_id: i32,
        out: &mut Vec<Outbound>,
    ) {
        let input = ghast_physics::TickInput {
            keys: keys(controls),
            yaw: pose.yaw,
            pitch: pose.pitch,
            using_item,
        };
        self.packets.clear();
        if let Some(r) = &mut self.rec
            && !r.started()
        {
            r.start_1_8(&self.player);
        }
        if let Some(r) = &mut self.rec {
            let w = &self.world;
            r.observe(self.player.pos, |x, y, z| {
                w.is_column_loaded(x >> 4, z >> 4)
                    .then(|| w.block_state(x, y, z).map_or(0, |s| u32::from(s.raw())))
            });
        }
        let riding = self.ride.is_some();
        if !riding {
            self.jump_bar.idle();
        }
        if riding {
            if let Some(r) = &mut self.rec {
                r.note_once("riding not representable");
            }
            self.step_ride(&input);
        } else if self.pistons.is_empty()
            && (!self.pistons.head_bounds_set() || self.heads_out_of_reach())
        {
            if self.asleep {
                self.step_asleep(&input);
            } else if !self.boats.is_empty() {
                self.step_beside_boats(&input);
            } else {
                let at = self.player.pos;
                let view = self.world.view(at[0] as i32, at[2] as i32);
                ghast_physics::v1_8::tick(&mut self.player, &input, &view, &mut self.packets);
            }
        } else {
            self.step_pistons(&input);
        }
        if riding && !self.pistons.is_empty() {
            if self.entities.is_some() {
                self.piston_phase = true;
            } else {
                self.tick_piston_blocks();
            }
        }
        if self.force_step_position != ForceStepPosition::Off && !riding {
            let p = &mut self.player;
            let cur = [p.pos[0], p.bb.min_y, p.pos[2]];
            force_position(
                &mut self.packets,
                cur,
                &mut p.sent.pos,
                &mut p.sent.ticks_since_pos,
                self.force_step_position,
            );
        }
        if let Some(r) = &mut self.rec {
            r.tick(
                &input,
                &crate::record::state_1_8(&self.player),
                &self.packets,
            );
        }
        push_packets(&self.packets, entity_id, out);
        sync_pose(pose, &self.player);
        // A moving world border advances with the client's clock.
        self.world.advance_time(50);
    }
}
