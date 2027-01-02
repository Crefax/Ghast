//! 1.16.5: the `WorldView` and `Sim` implementations — every entry point the engine calls,
//! including the world packets and the player's tick.

use super::records::RECORDED_VEHICLE_PACKETS;
use super::*;

/// `WorldView::state_query` of 1.16.5: the version's block facts of a raw state.
fn state_query_1_16(raw: u32, _: &crate::hands::Mining) -> Option<BlockQuery> {
    let s = ghast_data::v1_16_5::BlockState::from_id(u16::try_from(raw).ok()?)?;
    let info = s.block().info();
    Some(BlockQuery {
        exact: Some(crate::hands::ExactDig::V1_16_5),
        air: s.block().is_air(),
        water: info.name == "water",
        block: s.block().id(),
        hardness: if info.diggable {
            info.hardness.unwrap_or(-1.0)
        } else {
            -1.0
        },
        dig_material: info.material,
        harvest_tools: info.harvest_tools,
        selection: None,
        stairs: None,
        activates: activates_1_16(info.name),
    })
}

impl WorldView for Sim16 {
    world_view_forwards!(age: age);
    legacy_world_reads!(data: ghast_data::v1_16_5);

    fn column(&self, chunk_x: i32, chunk_z: i32) -> Option<&ghast_world::Column> {
        self.world.column(chunk_x, chunk_z)
    }

    // The join packet's codec, from the session's copy.
    fn dimension_info(&self) -> Option<crate::DimensionInfo> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let login: cb::Login = self.session.login.as_ref()?.decode_as().ok()?;
        let respawn = self.session.respawn.as_ref();
        let respawn = respawn.and_then(|r| r.decode_as::<cb::Respawn>().ok());
        let dimension = respawn.map_or(login.dimension, |r| r.dimension);
        super::info::codec_dimension(&login.dimension_codec, &dimension)
    }

    fn biome_registry(&self) -> Vec<crate::BiomeEntry> {
        use ghast_protocol::v1_16_5::play::clientbound::Login;
        let login = self.session.login.as_ref();
        let login = login.and_then(|r| r.decode_as::<Login>().ok());
        login.map_or_else(Vec::new, |p| super::info::codec_biomes(&p.dimension_codec))
    }

    fn biome_zoom_seed(&self) -> Option<i64> {
        self.session.login.as_ref().map(|_| self.rt.seed)
    }

    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.world.block_state(x, y, z).map(|s| u32::from(s.id()))
    }

    fn block_query(&self, x: i32, y: i32, z: i32) -> Option<BlockQuery> {
        let s = self.world.block_state(x, y, z)?;
        let info = s.block().info();
        let air = s.block().is_air();
        let passable = matches!(
            info.name,
            "water" | "lava" | "fire" | "nether_portal" | "end_portal"
        );
        Some(BlockQuery {
            exact: Some(crate::hands::ExactDig::V1_16_5),
            air,
            water: info.name == "water",
            block: s.block().id(),
            hardness: if info.diggable {
                info.hardness.unwrap_or(-1.0)
            } else {
                -1.0
            },
            dig_material: info.material,
            harvest_tools: info.harvest_tools,
            selection: if air || passable {
                None
            } else {
                Some(union(s.shape()).unwrap_or([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]))
            },
            stairs: None,
            activates: activates_1_16(info.name),
        })
    }

    fn state_query(&self, raw: u32) -> Option<BlockQuery> {
        state_query_1_16(raw, &crate::hands::Mining::default())
    }

    fn dig_snapshot(&self, factors: crate::hands::DigFactors) -> Option<crate::hands::DigSnapshot> {
        Some(crate::hands::DigSnapshot::new(
            state_query_1_16,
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
        // The oracle-verified 1.16.5 pick (outline shapes, model offsets, interaction shapes).
        use ghast_physics::pick::v1_16_5 as pick;
        let eye = [eyes.x, eyes.y, eyes.z];
        let hit = pick::pick(
            &self.world.view(eye[0] as i32, eye[2] as i32),
            eye,
            pick::rotation_vector(yaw, pitch),
            reach,
            None,
        );
        block_hit(&hit, eye)
    }
}

impl Sim for Sim16 {
    fn crosshair_target(&self, q: &PickQuery<'_>) -> Crosshair {
        // The oracle-verified GameRenderer.updateTargetedEntity (outline shapes, model
        // offsets, interaction shapes, then the entity ray).
        use ghast_physics::pick::v1_16_5 as pick;
        let held_block = q
            .held
            .and_then(ghast_data::v1_16_5::Item::from_id)
            .and_then(|i| ghast_data::v1_16_5::Block::from_name(i.info().name));
        // This tick's key handling picks from the camera: the feet plus the pose's eye height
        // (0.4 swimming, gliding or in a riptide spin).
        let eye = if q.now {
            [
                q.eyes.x,
                self.player.pos[1] + f64::from(self.player.eye_height()),
                q.eyes.z,
            ]
        } else {
            [q.eyes.x, q.eyes.y, q.eyes.z]
        };
        let look = pick::rotation_vector(q.rotation.0, q.rotation.1);
        if q.entities.is_empty() {
            // pick_target without entities is its block pick.
            let reach = if q.creative {
                pick::CREATIVE_REACH
            } else {
                pick::REACH
            };
            let hit = pick::pick(
                &self.world.view(eye[0] as i32, eye[2] as i32),
                eye,
                look,
                reach,
                held_block,
            );
            return Crosshair::Block(block_hit(&hit, eye));
        }
        let t = pick::pick_target(
            &self.world.view(eye[0] as i32, eye[2] as i32),
            &q.player_bb,
            eye,
            look,
            q.creative,
            held_block,
            q.entities,
        );
        modern_crosshair(t, eye)
    }

    fn crosshair_now(
        &self,
        eyes: Vec3,
        (yaw, pitch): (f32, f32),
        _look: Vec3,
        held: Option<u16>,
    ) -> Option<crate::BlockHit> {
        use ghast_physics::pick::v1_16_5 as pick;
        let held_block = held
            .and_then(ghast_data::v1_16_5::Item::from_id)
            .and_then(|i| ghast_data::v1_16_5::Block::from_name(i.info().name));
        let eye = [eyes.x, eyes.y, eyes.z];
        let hit = pick::pick(
            &self.world.view(eye[0] as i32, eye[2] as i32),
            eye,
            pick::rotation_vector(yaw, pitch),
            crate::hands::REACH,
            held_block,
        );
        block_hit(&hit, eye)
    }

    fn world_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        {
            use ghast_protocol::v1_16_5::play::clientbound::id;
            self.session.note(raw, id::LOGIN, id::RESPAWN);
        }
        if let Some(t) = &mut self.entities
            && t.wants(raw.id)
        {
            t.apply(raw)?;
            if self.nonliving.is_some() {
                self.nonliving_packet(raw)?;
            }
        }
        if self.rec.is_some() {
            self.record_world(raw)?;
            self.record_vehicle_packet(raw);
        }
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        if self.entities.is_some()
            && (raw.id == cb::id::SPAWN_ENTITY
                || (self.fishing.active() && raw.id == cb::id::ENTITY_METADATA))
        {
            self.fishing_packet(raw)?;
        }
        if raw.id == cb::id::TEAMS {
            if let Some(t) = &mut self.teams
                && !t.apply(&raw.body, super::teams::TeamLayout::Legacy1_16)
            {
                log::debug!("bad teams packet ({} B)", raw.body.len());
            }
            return Ok(());
        }
        if self.entities.is_some()
            && matches!(
                raw.id,
                cb::id::ENTITY_UPDATE_ATTRIBUTES
                    | cb::id::ENTITY_METADATA
                    | cb::id::ENTITY_VELOCITY
            )
        {
            self.mount_data_packet(raw)?;
        }
        if raw.id == cb::id::ENTITY_METADATA {
            return self.own_metadata(raw);
        }
        if matches!(raw.id, cb::id::SET_PASSENGERS | cb::id::VEHICLE_MOVE) {
            return self.vehicle_packet(raw);
        }
        if raw.id == cb::id::SPAWN_ENTITY_LIVING && self.entities.is_some() {
            self.mount_spawn(raw)?;
        }
        if !self.mounts.seen.is_empty()
            && matches!(
                raw.id,
                cb::id::ENTITY_TELEPORT
                    | cb::id::REL_ENTITY_MOVE
                    | cb::id::ENTITY_MOVE_LOOK
                    | cb::id::ENTITY_LOOK
                    | cb::id::ENTITY_HEAD_ROTATION
                    | cb::id::ENTITY_DESTROY
            )
        {
            self.watched_packet(raw)?;
        }
        if matches!(self.ride.as_deref(), Some(Ride16::Mount(_)))
            && matches!(
                raw.id,
                cb::id::ENTITY_TELEPORT
                    | cb::id::REL_ENTITY_MOVE
                    | cb::id::ENTITY_MOVE_LOOK
                    | cb::id::ENTITY_LOOK
                    | cb::id::ENTITY_HEAD_ROTATION
                    | cb::id::ENTITY_DESTROY
            )
        {
            self.mount_packet(raw)?;
        }
        if matches!(self.ride.as_deref(), Some(Ride16::Boat(_)))
            && matches!(
                raw.id,
                cb::id::ENTITY_TELEPORT
                    | cb::id::REL_ENTITY_MOVE
                    | cb::id::ENTITY_MOVE_LOOK
                    | cb::id::ENTITY_LOOK
            )
        {
            self.boat_packet(raw)?;
        }
        if matches!(self.ride.as_deref(), Some(Ride16::Cart(_)))
            && matches!(
                raw.id,
                cb::id::ENTITY_TELEPORT
                    | cb::id::REL_ENTITY_MOVE
                    | cb::id::ENTITY_MOVE_LOOK
                    | cb::id::ENTITY_LOOK
                    | cb::id::ENTITY_DESTROY
            )
        {
            self.cart_packet(raw)?;
        }
        if matches!(raw.id, cb::id::SPAWN_ENTITY | cb::id::ENTITY_DESTROY) {
            if self.glide.watch {
                self.rocket_packet(raw)?;
            }
            return Ok(());
        }
        let w = &mut self.world;
        match raw.id {
            cb::id::UPDATE_TIME => {
                // The client world's time (world age), which the piston move limit compares.
                let p: cb::UpdateTime = raw.decode_as()?;
                self.piston_time = p.age;
            }
            cb::id::LOGIN => {
                let p: cb::Login = raw.decode_as()?;
                self.pistons.clear();
                self.piston_carry.clear();
                self.piston_time = 0;
                // ClientPlayNetworkHandler.onGameJoin: the world gets the packet's dimension type.
                w.apply_login(&p);
                self.rt.own_id = p.entity_id;
                self.rt.rain_level = 0.0;
                self.new_world(&p.dimension, p.hashed_seed);
                // A new world, a new scoreboard.
                if let Some(t) = &mut self.teams {
                    t.clear();
                }
                // onGameJoin: a new interaction manager (respawns keep it).
                self.unacked.clear();
            }
            cb::id::RESPAWN => {
                let p: cb::Respawn = raw.decode_as()?;
                // onPlayerRespawn builds a new world (with the packet's dimension type, seed and
                // fresh weather) only when the world name changes.
                let new = *p.world_name != *w.world_name();
                self.pistons.clear();
                self.piston_carry.clear();
                w.apply_respawn(&p);
                if new {
                    self.rt.rain_level = 0.0;
                    self.new_world(&p.dimension, p.hashed_seed);
                }
            }
            cb::id::MAP_CHUNK => {
                let p: cb::MapChunk = raw.decode_as()?;
                // A full chunk replaces the column and its block entities.
                if p.ground_up && !self.pistons.is_empty() {
                    self.pistons.chunk_replaced(p.x, p.z);
                }
                w.apply_map_chunk(&p)?;
            }
            cb::id::UNLOAD_CHUNK => {
                let p: cb::UnloadChunk = raw.decode_as()?;
                if !self.pistons.is_empty() {
                    self.pistons.chunk_replaced(p.chunk_x, p.chunk_z);
                }
                w.apply_unload_chunk(&p);
            }
            cb::id::UPDATE_VIEW_POSITION => {
                w.apply_view_position(&raw.decode_as()?);
            }
            cb::id::UPDATE_VIEW_DISTANCE => {
                w.apply_view_distance(&raw.decode_as()?);
            }
            cb::id::BLOCK_CHANGE => {
                let p: cb::BlockChange = raw.decode_as()?;
                self.updates.push(p.location, p.r#type as u32);
                w.apply_block_change(&p);
                self.prune_block_entities();
            }
            cb::id::BLOCK_ACTION => return self.block_action(raw),
            cb::id::MULTI_BLOCK_CHANGE => {
                let p: cb::MultiBlockChange = raw.decode_as()?;
                let c = &p.chunk_coordinates;
                let sy = ((c.y << 12) as i32) >> 12;
                for &r in &p.records {
                    let local = (r & 0xFFF) as i32;
                    let pos = BlockPos::new(
                        c.x * 16 + ((local >> 8) & 15),
                        sy.wrapping_mul(16).wrapping_add(local & 15),
                        c.z * 16 + ((local >> 4) & 15),
                    );
                    self.updates.push(pos, ((r as u64) >> 12) as u32);
                }
                w.apply_multi_block_change(&p);
                self.prune_block_entities();
            }
            cb::id::EXPLOSION => {
                w.apply_explosion(&raw.decode_as()?);
                self.prune_block_entities();
            }
            cb::id::ACKNOWLEDGE_PLAYER_DIGGING => {
                self.action_answer(&raw.decode_as()?);
            }
            cb::id::WORLD_BORDER => {
                w.apply_world_border(&raw.decode_as()?);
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
        let abilities = self.player.abilities;
        let food = self.player.food_level;
        self.player = ghast_physics::v1_16_5::PlayerState::new([0.0; 3], 0.0, 0.0);
        self.piston_uncertain_at = None;
        self.pistons.reset_player();
        self.filed_pos = [0.0; 3];
        self.player.abilities = abilities;
        self.player.food_level = food;
        // A new client player: no spin, no use, not gliding, no rockets.
        self.ext.spin_attack = false;
        self.ext.riptide_ticks = 0;
        self.ext.fall_flying = false;
        self.ext.glide_pose = false;
        self.ext.sleeping = false;
        // (news of the old player's sleep the engine has not taken yet are not the new one's)
        self.sleep = None;
        self.set_bed(None);
        self.respawned_asleep = false;
        self.glide.rockets.clear();
        self.glide.pending.clear();
        self.ride = None;
        // A join or a respawn into another world emptied the tracker; a respawn in the same world
        // keeps the client's entities (`onPlayerRespawn`), and what the server sent for them.
        let t = self.entities.as_ref();
        self.mounts
            .seen
            .retain(|a| t.is_some_and(|t| t.get(a.id).is_some()));
        self.rt.using = None;
        self.rt.held.hands.set([(0, false, -1); 2]);
        self.server_flags = None;
        self.absorption_dirty |= self.absorption != 0.0;
        self.absorption = 0.0;
        self.air = None;
        self.update_slow();
    }

    fn respawn_player(&mut self, keep: u8) {
        // ClientPlayNetworkHandler.onPlayerRespawn: the new player is made with the old one's
        // sneak and sprint states as already sent (`createPlayer(.., isSneaking(),
        // isSprinting())`) and gets all of its entity data (`writeUpdatedEntries`): the sprint
        // flag comes along on every respawn. The pose does too, but `PlayerEntity.afterSpawn` then
        // stands the player up until its first tick's `updatePose` (`respawn_reset_crawl`: that
        // tick is not slowed). `copyMetadata` (keep bit 1) adds
        // `AttributeContainer.setFrom`: the speed base and modifiers, the sprint modifier
        // included; without it the speed attribute starts from its default, so a player sprinting
        // through such a respawn keeps the flag without the modifier (oracle
        // `respawn_reset_sprinting`). The rest of the flags byte comes along too (swimming,
        // fall flying: only the server's next flags byte ends a glide), the living flags' riptide
        // spin (`respawn_reset_spin`), the absorption and the sleeping position: a sleeper sleeps
        // on, its timer from 0, and its first tick puts it back on the bed (`baseTick`, golden
        // `sleep_respawn`). The hunger starts at the default 20 until the server's health update
        // (`respawn_reset_hungry_sprinting`). The air comes along as well, but only for the
        // client's own count (`respawn_reset_low_air`), which ghast does not keep.
        let old = &self.player;
        let (sprinting, sneaking) = (old.sprinting, old.input.sneaking);
        let swimming = old.swimming;
        let speed = (old.movement_speed_base, old.speed_modifiers);
        let flags = (self.ext.fall_flying, self.ext.spin_attack);
        let bed = self.bed;
        let kept = (self.server_flags, self.absorption, self.absorption_dirty);
        self.reset_player();
        let p = &mut self.player;
        p.sprinting = sprinting;
        p.swimming = swimming;
        p.sent.sprinting = sprinting;
        p.sent.sneaking = sneaking;
        p.food_level = 20;
        if keep & 1 != 0 {
            (p.movement_speed_base, p.speed_modifiers) = speed;
        }
        (self.ext.fall_flying, self.ext.spin_attack) = flags;
        if bed.is_some() {
            self.ext.sleeping = true;
            self.set_bed(bed);
            self.sleep = Some(bed);
            self.respawned_asleep = true;
        }
        (self.server_flags, self.absorption, self.absorption_dirty) = kept;
        self.update_slow();
    }

    fn teleport(&mut self, pose: &mut Pose, t: &Teleport) {
        if self.ride.is_some() && self.player.age > 0 {
            self.teleport_off();
        }
        self.player.yaw = pose.yaw;
        self.player.pitch = pose.pitch;
        let _reply =
            self.player
                .apply_teleport([t.x, t.y, t.z], t.yaw, t.pitch, rel_flags(t.flags));
        if let Some(r) = &mut self.rec {
            let p = &self.player;
            r.teleport(
                [t.x, t.y, t.z],
                t.yaw,
                t.pitch,
                t.flags,
                t.teleport_id,
                p.pos,
                p.yaw,
                p.pitch,
            );
        }
        sync_pose_16(pose, &self.player);
    }

    fn abilities(&mut self, a: Abilities) {
        let a = physics_abilities(a);
        if let Some(r) = &mut self.rec {
            r.abilities(&a);
        }
        self.player.apply_abilities(a);
    }

    fn food(&mut self, food: i32) {
        self.player.food_level = food;
    }

    fn eat(&mut self, points: i32) {
        // HungerManager.add: min(food + points, 20)
        self.player.food_level = (self.player.food_level + points).min(20);
    }

    fn sign_at(&self, pos: ghast_protocol::BlockPos) -> Option<bool> {
        // `BlockEntityType.SIGN.supports`: the standing and wall signs (`*_sign`)
        self.world
            .block_state(pos.x, pos.y, pos.z)
            .map(|s| s.block().name().ends_with("_sign"))
    }

    fn entity_event(&mut self, entity_id: i32, status: i8) {
        // FishingBobberEntity.handleStatus(31): a bobber on our player pulls it.
        if status == 31 {
            self.bobber_pull(entity_id);
        }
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
        e.levitation = effects.get(&25).map(|a| i32::from(*a));
        e.slow_falling = effects.contains_key(&28);
        e.dolphins_grace = effects.contains_key(&30);
    }

    #[inline]
    fn hands_at_packet(&mut self, inv: &ghast_inventory::Inventory) {
        // `canBeControlledByRider` (pig: carrot on a stick, strider: warped fungus on a stick)
        // reads the hands whenever it is asked: by each move packet of the mount too
        // (`isLogicalSideForUpdatingMovement` in `onEntityUpdate` / `onEntityPosition`).
        if matches!(self.ride.as_deref(), Some(Ride16::Mount(m)) if !m.mount.kind.is_horse_family())
        {
            self.stick_hands(inv);
        }
    }

    fn hand_items(&mut self, inv: &mut ghast_inventory::Inventory) {
        if !inv.take_player_touched() {
            return;
        }
        let hands = [inv.held().map(|s| s.id()), inv.offhand().map(|s| s.id())];
        if self.mounts.hands != hands {
            self.hands_changed(hands);
        }
    }

    fn boots(&mut self, depth_strider: u8, soul_speed: u8) {
        self.player.enchantments.depth_strider = depth_strider;
        self.player.enchantments.soul_speed = soul_speed;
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
            on_ground: p.sent.on_ground,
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
        p.sent.on_ground = before.on_ground;
        p.sent.ticks_since_pos = before.ticks_since_pos;
    }

    fn v1_16_5_player(&self) -> Option<&ghast_physics::v1_16_5::PlayerState> {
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

    #[cfg(all(test, ghast_modern, feature = "v1_8", feature = "v1_16_5"))]
    fn test_set_own_id(&mut self, id: i32) {
        self.rt.own_id = id;
    }

    fn eye_height(&self) -> Option<f64> {
        // getStandingEyeHeight of the pose (crouching 1.27; swimming, gliding, riptide 0.4).
        Some(f64::from(self.player.eye_height()))
    }

    fn attack_hurts(&self, e: &ghast_entity::Entity) -> bool {
        // 1.16.5 `damage` on the client: `OtherClientPlayerEntity` always, boats and minecarts
        // (`world.isClient` → true), the end crystal, the ghast fireball (an attacker given),
        // the shulker bullet. LivingEntity is false on the client; paintings / item frames
        // are skipped by `handleAttack`; small / dragon fireballs and wither skulls are never
        // damaged.
        if e.is_player() {
            return true;
        }
        ghast_entity::v1_16_5::info(e.entity_type()).is_some_and(|i| {
            matches!(
                i.name,
                "boat" | "end_crystal" | "fireball" | "shulker_bullet"
            ) || i.name.ends_with("minecart")
        })
    }

    fn attack_slow(&mut self, _target: i32, _yaw: f32, knockback: i32, sprint_bonus: bool) {
        let p = &mut self.player;
        if super::attack_knockback_applies(knockback, p.sprinting, sprint_bonus) {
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

    fn search_order(&self, e: &ghast_entity::Entity) -> Option<(i32, i32, i32, u32)> {
        self.entities.as_ref()?.search_order(e.id())
    }

    #[inline]
    fn take_living_flags(&mut self) -> Option<u8> {
        self.living_flags.take()
    }

    #[inline]
    fn take_absorption(&mut self) -> Option<f32> {
        std::mem::take(&mut self.absorption_dirty).then_some(self.absorption)
    }

    #[inline(always)]
    fn has_news(&self) -> bool {
        self.sleep.is_some()
    }

    fn wake_up(&mut self) {
        self.wake_up_now();
    }

    fn take_sleep(&mut self, pose: &mut Pose) -> Option<Option<ghast_protocol::BlockPos>> {
        // Tested before taking: no store on the plain tick.
        self.sleep?;
        let s = self.sleep.take()?;
        if let Some(b) = s {
            // `LivingEntity.baseTick` of the player's first tick: setPositionInBed
            if std::mem::take(&mut self.respawned_asleep) {
                self.player.set_position(
                    f64::from(b.x) + 0.5,
                    f64::from(b.y) + 0.6875,
                    f64::from(b.z) + 0.5,
                );
            }
            let [x, y, z] = self.player.pos;
            pose.pos = Vec3::new(x, y, z);
        }
        Some(s)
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

    fn velocity_now(&self) -> Vec3 {
        let v = self.player.vel;
        Vec3::new(v[0], v[1], v[2])
    }

    fn world_packet_ids(&self) -> Vec<i32> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let mut ids: Vec<i32> = self.world.packet_ids().collect();
        // The server's answers to the dig actions.
        ids.push(cb::id::ACKNOWLEDGE_PLAYER_DIGGING);
        // Our own entity data: the shared flags, the riptide spin flag.
        ids.push(cb::id::ENTITY_METADATA);
        // Riding: boarding and the server's boat corrections.
        ids.extend([cb::id::SET_PASSENGERS, cb::id::VEHICLE_MOVE]);
        // Pistons: the client moves the blocks itself.
        ids.push(cb::id::BLOCK_ACTION);
        // Asleep: the server's wake-up.
        if self.bed.is_some() {
            ids.push(cb::id::ANIMATION);
        }
        // Gliding: the server's flag 7 (our entity data) and the rockets it attaches to us.
        if self.glide.watch {
            ids.extend([cb::id::SPAWN_ENTITY, cb::id::ENTITY_DESTROY]);
        }
        // A recording: every packet of a living mount ([`Sim16::record_vehicle_packet`]).
        if self.rec.is_some() {
            ids.extend(RECORDED_VEHICLE_PACKETS);
        }
        ids
    }

    fn take_filter_dirty(&mut self) -> bool {
        self.rt.held.filter_dirty.replace(false)
    }

    // Out of line: inlined, it makes `Engine::handle` (every inbound packet) dearer.
    #[inline(never)]
    fn weather(&mut self, reason: u8, value: f32) {
        // ClientPlayNetworkHandler.onGameStateChange: RAIN_STARTED sets the gradient to 0 (the
        // server raises it with RAIN_GRADIENT_CHANGED), RAIN_STOPPED to 1, the gradient change
        // to the value (clamped to 0..1, World.setRainGradient).
        self.rt.rain_level = match reason {
            1 => 0.0,
            2 => 1.0,
            _ => value.clamp(0.0, 1.0),
        };
    }

    // Out of line: the engine's key handling inlines it for every held stack.
    #[inline(never)]
    fn item_use_facts(
        &self,
        stack: &ghast_inventory::Stack,
        off_hand: bool,
        mut held: HeldItem,
    ) -> HeldItem {
        let trident = u16::try_from(stack.id())
            .ok()
            .and_then(ghast_data::v1_16_5::Item::from_id)
            .is_some_and(|i| i.info().name == "trident");
        let mut level = 0;
        if trident {
            // TridentItem.use: FAIL when the next point of damage breaks it, and with riptide
            // out of water and rain.
            let (lvl, damage) = trident_nbt(stack);
            level = lvl;
            held.usable = held.usable && damage < 250 - 1 && (lvl == 0 || self.wet());
            // A riptide trident: read our entity data (the spin flag) from now on.
            if lvl > 0 && !self.rt.held.watch.replace(true) {
                self.rt.held.filter_dirty.set(true);
            }
        }
        // FireworkItem.use: SUCCESS with a swing while gliding (the server spawns the rocket);
        // otherwise PASS.
        held.swing_on_use = held.swing_on_use
            || (self.ext.fall_flying
                && u16::try_from(stack.id())
                    .ok()
                    .and_then(ghast_data::v1_16_5::Item::from_id)
                    .is_some_and(|i| i.info().name == "firework_rocket"));
        let starts =
            held.usable && (!held.food || held.always_edible || self.player.food_level < 20);
        let mut h = self.rt.held.hands.get();
        h[usize::from(off_hand)] = (level, starts, self.player.age);
        self.rt.held.hands.set(h);
        held
    }

    fn entity_config(&self) -> Option<ghast_entity::Config> {
        self.entities.as_ref().map(|t| t.config())
    }

    fn set_entities(&mut self, config: Option<ghast_entity::Config>) {
        if self.entity_config() == config {
            return;
        }
        // Teams sent before are not known (all pushes allowed).
        self.teams = config.is_some().then(Box::default);
        self.entities = config.map(|c| {
            let mut t = Self::tracker(c);
            self.session.replay(|r| {
                if let Err(e) = t.apply(r) {
                    log::debug!("entity tracker: session packet 0x{:02x}: {e}", r.id);
                }
            });
            t
        });
        // A new tracker starts empty: so do the simulated entities.
        if let Some(n) = &mut self.nonliving {
            n.clear();
        }
        if self.fishing.gone() {
            self.rt.held.filter_dirty.set(true);
        }
        use ghast_physics::v1_16_5::MountKind;
        let (carrot, fungus) = (
            self.mounts.holds_stick(MountKind::Pig),
            self.mounts.holds_stick(MountKind::Strider),
        );
        if let Some(t) = self.entities.as_mut() {
            t.set_steering_items(carrot, fungus);
        }
        self.update_slow();
    }

    fn entity_packet_ids(&self) -> Vec<i32> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        // Our bobber's entity data (hooked, biting) even when the tracker does not read it.
        let fishing: &[i32] = if self.fishing.active() {
            &[cb::id::ENTITY_METADATA]
        } else {
            &[]
        };
        self.entities
            .as_ref()
            .map(|t| {
                t.packet_ids()
                    .chain([cb::id::TEAMS])
                    .chain(fishing.iter().copied())
                    .collect()
            })
            .unwrap_or_default()
    }

    #[inline(always)]
    fn tick_entities(&mut self, pose: &mut Pose) {
        // Without a tracker nothing ticks (`around` is only filled with one).
        if let Some(t) = self.entities.as_mut() {
            if let Some(n) = &mut self.nonliving {
                Self::nonliving_before_tick(n, t);
            }
            // checkEntityChunkPos right after the player's tick.
            t.self_filed(self.filed_pos);
            self.tick_tracked(pose);
            // The mount we ride: the client view's copy of it is where our tick left it.
            if let Some(Ride16::Mount(r)) = self.ride.as_deref()
                && let Some(t) = self.entities.as_mut()
            {
                mount_view(t, r.id, &r.mount);
            }
            // Each non-living entity's own client tick.
            if self.nonliving.is_some() {
                self.tick_nonliving();
            }
            // our bobber (only with a tracker: `set_entities` drops it)
            if self.fishing.active() {
                self.tick_fishing();
            }
        }
        // Attached rockets make the tick slow: the common tick reads one inline flag.
        if self.slow && !self.glide.rockets.is_empty() {
            // The rockets that tick after us (after the pushes of the entities after us).
            let (yaw, pitch) = (self.player.yaw, self.player.pitch);
            self.tick_rockets(false, yaw, pitch);
            let p = &self.player;
            pose.motion = Vec3::new(p.vel[0], p.vel[1], p.vel[2]);
        }
        // The block entities tick last; then ClientWorld.tick advances the world time.
        if !self.pistons.is_empty() && (self.ride.is_none() || self.entities.is_some()) {
            self.tick_piston_phase(pose);
        }
        self.piston_time = self.piston_time.wrapping_add(1);
    }

    #[inline(always)]
    fn modern_inputs(&self) -> bool {
        // The elytra is read on jump presses in the air (a glide never starts on the ground).
        !self.player.on_ground
    }

    fn pre_tick(&mut self, inv: &ghast_inventory::Inventory, t: &crate::sim::PreTick) -> bool {
        if t.controls.jump {
            let e = Self::elytra_equipped(inv);
            if e != self.ext.elytra {
                self.ext.elytra = e;
                self.update_slow();
            }
            if e && !self.glide.watch {
                self.glide.watch = true;
                self.rt.held.filter_dirty.set(true);
            }
        }
        true
    }

    fn gliding(&self) -> bool {
        self.ext.fall_flying
    }

    fn mount_jump(&self) -> Option<crate::common::MountJump> {
        match self.ride.as_deref()? {
            Ride16::Mount(_) => Some(crate::common::MountJump {
                bar: self.ext.mount_jump_bar(),
                ticks: self.ext.mount_jump_ticks,
                dash_cooldown: 0,
            }),
            _ => None,
        }
    }

    #[inline(always)]
    fn keeps_head_yaw(&self) -> bool {
        true
    }

    fn pick_with_head_yaw(&self) -> bool {
        // BoatEntity.onPassengerLookAround → copyEntityData sets the head yaw to every turn.
        matches!(
            self.ride.as_deref(),
            Some(Ride16::Mount(_) | Ride16::Cart(_))
        )
    }

    fn vehicle(&self) -> Option<crate::common::Vehicle> {
        if let Some(Ride16::Mount(r)) = self.ride.as_deref() {
            let m = &r.mount;
            return Some(crate::common::Vehicle {
                entity_id: r.id,
                pos: Vec3::new(m.pos[0], m.pos[1], m.pos[2]),
                yaw: m.yaw,
                pitch: m.pitch,
                on_ground: m.on_ground,
                controlled: m.controlled(),
            });
        }
        if let Some(Ride16::Cart(c)) = self.ride.as_deref() {
            let m = &c.cart;
            return Some(crate::common::Vehicle {
                entity_id: c.id,
                pos: Vec3::new(m.pos[0], m.pos[1], m.pos[2]),
                yaw: m.yaw,
                pitch: m.pitch,
                on_ground: false,
                controlled: false,
            });
        }
        let Some(Ride16::Boat(r)) = self.ride.as_deref() else {
            return None;
        };
        let b = &r.boat;
        Some(crate::common::Vehicle {
            entity_id: r.id,
            pos: Vec3::new(b.pos[0], b.pos[1], b.pos[2]),
            yaw: b.yaw,
            pitch: b.pitch,
            on_ground: b.on_ground,
            controlled: true,
        })
    }

    fn mount_rules(&self, entity_id: i32) -> Option<ghast_inventory::MountRules> {
        // HorseScreenHandler: the saddle slot asks canBeSaddled (alive, not a baby (entity data
        // 15), tame (horse flags 16, bit 2); never for llamas), the armor slot isHorseArmor
        // (horse armor for horses, carpets for llamas and trader llamas).
        use ghast_inventory::{MountArmor, MountRules};
        let t = self.entities.as_ref()?;
        let e = t.get(entity_id)?;
        let armor = match ghast_entity::v1_16_5::info(e.entity_type())?.name {
            "llama" | "trader_llama" => return Some(MountRules::new(false, MountArmor::Carpet)),
            "horse" => MountArmor::HorseArmor,
            "donkey" | "mule" | "zombie_horse" | "skeleton_horse" => MountArmor::None,
            _ => return None,
        };
        if !t.config().metadata {
            return None;
        }
        let m = e.metadata();
        let alive = ghast_entity::v1_16_5::health(e).is_none_or(|h| h > 0.0);
        let baby = matches!(m.get(15), Some(ghast_entity::MetaValue::Bool(true)));
        let tame = m.byte(16).unwrap_or(0) & 2 != 0;
        Some(MountRules::new(alive && !baby && tame, armor))
    }

    fn take_reply(&mut self) -> Option<Outbound> {
        self.reply.take()
    }

    fn tick_border_outside(&mut self) {
        self.world.advance_time(50);
    }

    fn in_nether_portal(&self) -> bool {
        self.ride.is_none()
            && touches_block(&self.player.bb, 0.001, |x, y, z| {
                let b = self.world.block_state(x, y, z);
                b.is_some_and(|b| b.block().info().name == "nether_portal")
            })
    }

    fn entities_mut(&mut self) -> Option<&mut ghast_entity::Entities> {
        self.entities.as_mut().map(|t| t.store_mut())
    }

    fn set_entity_push(&mut self, on: bool) {
        self.entity_push = on;
    }

    fn set_entity_physics(&mut self, on: bool) {
        self.set_nonliving(on);
    }

    fn predict_air(&mut self, x: i32, y: i32, z: i32) {
        self.world
            .set_block_state(x, y, z, ghast_data::v1_16_5::BlockState::AIR);
    }

    fn dig_sent(
        &mut self,
        pos: BlockPos,
        status: crate::common::DigStatus,
        broken: bool,
        _sequence: i32,
        player: Vec3,
    ) {
        use crate::common::DigStatus;
        // sendPlayerAction (start, abort, stop) records the action, then breakBlock.
        if matches!(
            status,
            DigStatus::Start | DigStatus::Abort | DigStatus::Finish
        ) {
            self.unacked
                .put(pos, status.id() as u8, [player.x, player.y, player.z]);
        }
        if broken {
            // breakBlock: the block's fluid (`FluidState.getBlockState`) takes its place: a
            // waterlogged block leaves a water source.
            use ghast_data::FluidKind;
            use ghast_data::v1_16_5::{Block, BlockState};
            let Some(old) = self.world.block_state(pos.x, pos.y, pos.z) else {
                return;
            };
            let left = match old.fluid().map(|f| f.kind) {
                Some(FluidKind::Water) => Block::WATER.default_state(),
                Some(FluidKind::Lava) => Block::LAVA.default_state(),
                None => BlockState::AIR,
            };
            log::debug!(
                "predicted the break of {} at {pos:?}: {}",
                old.block().name(),
                left.block().name()
            );
            self.world.set_block_state(pos.x, pos.y, pos.z, left);
        }
    }

    fn hands_busy(&self) -> bool {
        matches!(self.ride.as_deref(), Some(Ride16::Boat(r)) if r.busy)
    }

    fn can_destroy(&self, held: &ghast_inventory::Stack, pos: BlockPos) -> bool {
        self.world
            .block_state(pos.x, pos.y, pos.z)
            .is_none_or(|s| crate::sim::adventure::v1_16_5(held, s))
    }

    fn place_rules(
        &self,
        q: &crate::sim::predict::PlaceQuery<'_>,
    ) -> crate::sim::predict::PlaceRules {
        crate::sim::place116::rules(&self.world, &self.player.bb, q)
    }

    fn air_use(&self, q: &crate::sim::predict::AirQuery<'_>) -> crate::sim::predict::AirAnswer {
        let p = &self.player;
        crate::sim::use116::air_use(
            &crate::sim::use116::Ctx {
                world: &self.world,
                bb: p.bb,
                climbing: !p.spectator && crate::sim::use116::climbing(&self.world, p.pos),
                eye_y: p.pos[1] + f64::from(p.eye_height()),
                ultrawarm: self.ext.ultrawarm,
                fall_flying: self.ext.fall_flying,
                entities: self.entities.as_deref(),
                own_id: self.rt.own_id,
            },
            q,
        )
    }

    fn air_use_sent(&mut self, blocks: &[(BlockPos, u32)]) {
        for &(p, id) in blocks {
            if let Some(s) = u16::try_from(id)
                .ok()
                .and_then(ghast_data::v1_16_5::BlockState::from_id)
            {
                log::debug!("item use set {} at {p:?}", s.block().name());
                self.world.set_block_state(p.x, p.y, p.z, s);
            }
        }
    }

    fn place_sent(&mut self, p: &crate::sim::predict::PlaceSent<'_>) -> bool {
        // interactBlock → useOnBlock on the client world: the oracle-proven rules
        // (`ghast_data::v1_16_5::place`); the server's block updates settle the rest
        let player = self.player.bb;
        if let Some(used) =
            crate::sim::place116::sent(&mut self.world, &player, p, &mut self.player.food_level)
        {
            log::debug!("place at {:?}: item used {used}", p.pos);
            return used;
        }
        // not decided there: the plain placements known before (pillars, logs...)
        let Some((at, state)) = self.plain_placement(p) else {
            return false;
        };
        log::debug!("predicted {} at {at:?}", state.block().name());
        self.world.set_block_state(at.x, at.y, at.z, state);
        true
    }

    fn food_level(&self) -> Option<i32> {
        Some(self.player.food_level)
    }

    #[cfg(test)]
    fn test_drop_search_order(&mut self, id: i32) {
        if let Some(t) = &mut self.entities {
            t.test_drop_search_order(id);
        }
    }

    #[cfg(test)]
    fn set_player_pos(&mut self, p: Vec3) {
        self.player.set_position(p.x, p.y, p.z);
        if let Some(n) = &mut self.nonliving {
            n.own_before = self.player.pos;
        }
    }

    #[inline(always)]
    fn records_digs(&self) -> bool {
        true
    }

    fn predictions_pending(&self) -> bool {
        !self.unacked.is_empty()
    }

    fn take_snap(&mut self) -> Option<Vec3> {
        if !std::mem::take(&mut self.snapped) {
            return None;
        }
        let p = self.player.pos;
        Some(Vec3::new(p[0], p[1], p[2]))
    }

    fn held_item(&self, id: u16, count: u8, efficiency: u8) -> HeldItem {
        held_item_facts(DataSet::V1_16_5, id, count, efficiency)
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
            r.entity_id = (self.rt.own_id != i32::MIN).then_some(self.rt.own_id);
            r.start_1_16(&self.player);
        }
        if let Some(r) = &mut self.rec {
            let w = &self.world;
            r.observe(self.player.pos, |x, y, z| {
                w.is_column_loaded(x >> 4, z >> 4)
                    .then(|| w.block_state(x, y, z).map_or(0, |s| u32::from(s.id())))
            });
        }
        if self.slow || using_item || !self.pistons.is_empty() {
            self.slow_tick(&input, out);
        } else {
            let at = self.player.pos;
            let view = self.world.view(at[0] as i32, at[2] as i32);
            ghast_physics::v1_16_5::tick(&mut self.player, &input, &view, &mut self.packets);
        }
        // ClientWorld.checkEntityChunkPos after the player's tick.
        self.filed_pos = self.player.pos;
        if self.force_step_position != ForceStepPosition::Off {
            let p = &mut self.player;
            let cur = p.pos;
            force_position(
                &mut self.packets,
                cur,
                &mut p.sent.pos,
                &mut p.sent.ticks_since_pos,
                self.force_step_position,
            );
        }
        if self.rec.is_some() {
            self.record_tick(&input);
        }
        push_packets(&self.packets, entity_id, out);
        sync_pose_16(pose, &self.player);
        self.world.advance_time(50);
    }
}
