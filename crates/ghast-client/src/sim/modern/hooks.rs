//! Modern versions: the `WorldView` and `Sim` implementations — every entry point the engine
//! calls, including the world packets and the player's tick.

use super::blocks::{fluid_left_behind, outline_box};
use super::*;

/// `WorldView::state_query` of the version: the block facts of a raw state with the
/// player's mining attributes `m`.
fn state_query_modern(raw: u32, m: &crate::hands::Mining) -> Option<BlockQuery> {
    let s = BlockState::from_id(u16::try_from(raw).ok()?)?;
    let d = s.block().data();
    Some(BlockQuery {
        exact: Some(super::exact_dig(crate::hands::ModernDig {
            state: s.id(),
            mining_efficiency: m.efficiency,
            block_break_speed: m.break_speed,
            submerged_mining_speed: m.submerged,
            conduit_power: m.conduit_power,
        })),
        air: s.is_air(),
        water: s.block().name() == "water",
        block: s.block().default_state().id(),
        hardness: if d.diggable {
            d.hardness.unwrap_or(-1.0)
        } else {
            -1.0
        },
        dig_material: None,
        harvest_tools: &[],
        selection: None,
        stairs: None,
        activates: super::blocks::activates(s),
    })
}

impl ModernSim {
    /// The player's mining attributes now.
    fn mining_now(&self) -> crate::hands::Mining {
        crate::hands::Mining {
            efficiency: self.mining[0].value(),
            break_speed: self.mining[1].value(),
            submerged: self.mining[2].value(),
            conduit_power: self.conduit_power,
        }
    }
}

impl WorldView for ModernSim {
    world_view_forwards!(age: age);

    fn border(&self) -> Option<&ghast_world::Border> {
        Some(self.world.border())
    }

    /// `WorldBorder.isWithinBounds(BlockPos)`: the block's corner.
    fn in_border(&self, pos: BlockPos) -> bool {
        crate::sim::predict::modern_border_contains(
            &ghast_physics::BlockView::world_border(&self.world),
            self.world.border().portal_boundary,
            pos,
        )
    }

    fn biome_at(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        self.world.biome_at(x, y, z)
    }

    fn biome_name(&self, id: u16) -> Option<&str> {
        self.world.biome_name(id)
    }

    fn dimension_info(&self) -> Option<crate::DimensionInfo> {
        let d = &self.world.dimension()?.kind;
        Some(crate::DimensionInfo {
            type_name: Some(d.name.clone()),
            min_y: d.min_y,
            height: d.height,
            has_skylight: d.has_skylight,
            has_ceiling: d.has_ceiling,
            ambient_light: d.ambient_light,
            sea_level: self.world.sea_level(),
            data: d.nbt.as_ref().and_then(|n| n.parse().ok()?),
        })
    }

    fn biome_registry(&self) -> Vec<crate::BiomeEntry> {
        let r = self.world.registries();
        // Without data (biomes not kept) the names alone.
        let data = |k: usize| r.biome_data.get(k)?.as_ref()?.parse().ok()?;
        let names = r.biome_names.iter().enumerate();
        let entry = names.map(|(k, name)| {
            Some(crate::BiomeEntry {
                id: u16::try_from(k).ok()?,
                name: name.to_string(),
                data: data(k),
            })
        });
        entry.flatten().collect()
    }

    fn biome_zoom_seed(&self) -> Option<i64> {
        if super::super::world::BLOCK_BIOMES {
            return None;
        }
        self.world.dimension().map(|_| self.world.biome_zoom_seed())
    }

    fn block_entity_at(&self, x: i32, y: i32, z: i32) -> Option<&ghast_world::BlockEntity> {
        self.world.block_entity(x, y, z)
    }

    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.state(x, y, z).map(|s| u32::from(s.id()))
    }

    fn build_height(&self) -> Option<(i32, i32)> {
        self.world
            .dimension()
            .map(|d| (d.kind.min_y, d.kind.height))
    }

    fn block_query(&self, x: i32, y: i32, z: i32) -> Option<BlockQuery> {
        let s = self.state(x, y, z)?;
        let d = s.block().data();
        let hardness = if d.diggable {
            d.hardness.unwrap_or(-1.0)
        } else {
            -1.0
        };
        Some(BlockQuery {
            exact: Some(super::exact_dig(crate::hands::ModernDig {
                state: s.id(),
                mining_efficiency: self.mining[0].value(),
                block_break_speed: self.mining[1].value(),
                submerged_mining_speed: self.mining[2].value(),
                conduit_power: self.conduit_power,
            })),
            air: s.is_air(),
            water: s.block().name() == "water",
            block: s.block().default_state().id(),
            hardness,
            // The modern destroy progress replaces tool groups and harvest lists.
            dig_material: None,
            harvest_tools: &[],
            selection: outline_box(s),
            stairs: None,
            activates: super::blocks::activates(s),
        })
    }

    fn state_query(&self, raw: u32) -> Option<BlockQuery> {
        state_query_modern(raw, &self.mining_now())
    }

    fn dig_snapshot(&self, factors: crate::hands::DigFactors) -> Option<crate::hands::DigSnapshot> {
        Some(crate::hands::DigSnapshot::new(
            state_query_modern,
            self.mining_now(),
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
        use super::pick;
        // The modern look vector (`calculateViewVector`, double-index sine table).
        let view = pick::view_vector(yaw, pitch);
        let eye = [eyes.x, eyes.y, eyes.z];
        // Survival reach on both rays: the entity range (3) is shorter, the block range wins.
        let hit = pick::pick(&self.world, eye, view, reach, 3.0, None);
        block_hit(&hit, eye)
    }
}

impl Sim for ModernSim {
    fn crosshair_now(
        &self,
        _eyes: Vec3,
        (yaw, pitch): (f32, f32),
        _look: Vec3,
        held: Option<u16>,
    ) -> Option<crate::BlockHit> {
        use super::pick;
        let p = &self.player;
        // Minecraft.pick at partial tick 1: the eye lerps from the old position.
        let eye = pick::eye_position(p.pos, self.old_pos, p.dims.eye_height);
        let held_block = held
            .and_then(super::data::Item::from_id)
            .and_then(super::data::Item::block);
        let hit = pick::pick(
            &self.world,
            eye,
            pick::view_vector(yaw, pitch),
            self.ranges[0].value(),
            self.ranges[1].value(),
            held_block,
        );
        block_hit(&hit, eye)
    }

    fn world_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use super::proto::play::clientbound as cb;
        self.session.note(raw, cb::id::LOGIN, cb::id::RESPAWN);
        match raw.id {
            cb::id::BLOCK_ACTION => return self.block_action(raw),
            cb::id::UPDATE_TIME => {
                // ClientLevel.setTimeFromServer: the game time the piston move limit compares.
                self.piston_clock = (raw.decode_as::<cb::UpdateTime>()?.age, self.player.age);
                if self.rec.is_some() {
                    self.record_vehicle_packet(raw);
                }
                return Ok(());
            }
            cb::id::UNLOAD_CHUNK | cb::id::MAP_CHUNK if !self.pistons.is_empty() => {
                // The column's block entities go (a full chunk brings its own).
                if raw.body.len() >= 8 {
                    let x =
                        i32::from_be_bytes([raw.body[0], raw.body[1], raw.body[2], raw.body[3]]);
                    let z =
                        i32::from_be_bytes([raw.body[4], raw.body[5], raw.body[6], raw.body[7]]);
                    self.pistons.chunk_replaced(x, z);
                }
            }
            _ => {}
        }
        match raw.id {
            cb::id::ENTITY_METADATA | cb::id::SPAWN_ENTITY | cb::id::ENTITY_DESTROY => {
                self.own_entity_packet(raw)?;
            }
            cb::id::SET_PASSENGERS | cb::id::VEHICLE_MOVE => self.vehicle_packet(raw)?,
            cb::id::ENTITY_EQUIPMENT => self.mount_equipment(raw)?,
            cb::id::ENTITY_TELEPORT
            | cb::id::SYNC_ENTITY_POSITION
            | cb::id::REL_ENTITY_MOVE
            | cb::id::ENTITY_MOVE_LOOK
            | cb::id::ENTITY_LOOK
            | cb::id::ENTITY_VELOCITY
                if self.vehicles.is_some() =>
            {
                if let Some(v) = &mut self.vehicles {
                    v.apply(raw)?;
                }
            }
            cb::id::RESPAWN => {
                self.riding = None;
                self.parked = None;
                let p = raw.decode_as::<cb::Respawn>()?;
                self.portal_cooldown = p.world_state.portal_cooldown;
            }
            cb::id::LOGIN => {
                self.riding = None;
                self.parked = None;
                if self.vehicles.take().is_some() {
                    self.filter_dirty = true;
                }
                let p = raw.decode_as::<cb::Login>()?;
                self.own.id = p.entity_id;
                self.portal_cooldown = p.world_state.portal_cooldown;
                // (the teams stay: the scoreboard is the play listener's, `drop_level`)
                self.own.rockets.clear();
                self.own.mounts.clear();
            }
            _ => {}
        }
        if raw.id == cb::id::TEAMS {
            if let Some(t) = &mut self.teams
                && !t.apply(&raw.body, super::TEAM_LAYOUT)
            {
                log::debug!("bad set_player_team packet ({} B)", raw.body.len());
            }
            return Ok(());
        }
        // The tracker also reads map_chunk / unload_chunk (which columns tick): the world gets
        // the same packets below.
        if let Some(t) = &mut self.entities
            && t.wants(raw.id)
        {
            // 26.3 puts a sleeping entity on a bed only when a bed is there
            let world = &self.world;
            t.apply_body_in(raw.id, &raw.body, &mut |p| sleep_height(world, p))?;
        }
        if self.nonliving.is_some() {
            self.nonliving_packet(raw)?;
        }
        if self.entities.is_some()
            && (raw.id == cb::id::SPAWN_ENTITY
                || (self.fishing.active() && raw.id == cb::id::ENTITY_METADATA))
        {
            self.fishing_packet(raw)?;
        }
        if self.rec.is_some() {
            self.record_world(raw)?;
            self.record_vehicle_packet(raw);
        }
        if raw.id == cb::id::ENTITY_VELOCITY && self.riding.is_some() {
            self.vehicle_motion(raw)?;
        }
        if Some(raw.id) == super::ADD_ENTITY_MOTION && self.riding.is_some() {
            self.vehicle_add_motion(raw)?;
        }
        if (self.own.dash_watch || self.riding.is_some())
            && matches!(
                raw.id,
                cb::id::ENTITY_TELEPORT
                    | cb::id::SYNC_ENTITY_POSITION
                    | cb::id::REL_ENTITY_MOVE
                    | cb::id::ENTITY_MOVE_LOOK
            )
        {
            self.vehicle_moved(raw)?;
        }
        // The vehicles-only tracker follows the level and its columns (which entities tick).
        if let Some(v) = &mut self.vehicles
            && matches!(
                raw.id,
                cb::id::LOGIN | cb::id::RESPAWN | cb::id::MAP_CHUNK | cb::id::UNLOAD_CHUNK
            )
        {
            v.apply(raw)?;
        }
        match raw.id {
            // Batch timing needs the arrival time: the engine routes these (Inbound).
            cb::id::CHUNK_BATCH_START | cb::id::CHUNK_BATCH_FINISHED => return Ok(()),
            // ClientLevel.setServerVerifiedBlockState: a predicted block keeps the client's
            // state until the ack.
            cb::id::BLOCK_CHANGE | cb::id::MULTI_BLOCK_CHANGE if !self.predictions.is_empty() => {
                let r = self.verified_block_updates(raw);
                self.prune_block_entities();
                return r;
            }
            cb::id::ACKNOWLEDGE_PLAYER_DIGGING => {
                let p: cb::AcknowledgePlayerDigging = raw.decode_as()?;
                self.end_predictions(p.sequence_id);
                return Ok(());
            }
            cb::id::BLOCK_CHANGE if self.updates.on => {
                let p: cb::BlockChange = raw.decode_as()?;
                self.updates.push(p.location, p.r#type as u32);
                self.world.apply_block_change(&p);
                self.prune_block_entities();
                return Ok(());
            }
            cb::id::MULTI_BLOCK_CHANGE if self.updates.on => {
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
                self.world.apply_multi_block_change(&p);
                self.prune_block_entities();
                return Ok(());
            }
            _ => {}
        }
        // Decode only this world packet: the packet-set enum's decode_raw (behind
        // World::handle_raw) would link every decoder of the version into the binary.
        use super::proto::play::clientbound::ClientboundPlayPacket as P;
        use ghast_world::WorldError;
        let d = |r: Result<P, ghast_protocol::DecodeError>| r.map_err(WorldError::Decode);
        let applied = if raw.id == cb::id::MAP_CHUNK {
            self.world.apply_map_chunk_body(&raw.body)
        } else {
            let p = match raw.id {
                cb::id::LOGIN => d(raw.decode_as().map(P::Login))?,
                cb::id::RESPAWN => d(raw.decode_as().map(P::Respawn))?,
                cb::id::UNLOAD_CHUNK => d(raw.decode_as().map(P::UnloadChunk))?,
                cb::id::BLOCK_CHANGE => d(raw.decode_as().map(P::BlockChange))?,
                cb::id::MULTI_BLOCK_CHANGE => d(raw.decode_as().map(P::MultiBlockChange))?,
                cb::id::CHUNK_BIOMES => d(raw.decode_as().map(P::ChunkBiomes))?,
                cb::id::UPDATE_VIEW_POSITION => d(raw.decode_as().map(P::UpdateViewPosition))?,
                cb::id::UPDATE_VIEW_DISTANCE => d(raw.decode_as().map(P::UpdateViewDistance))?,
                cb::id::INITIALIZE_WORLD_BORDER => {
                    d(raw.decode_as().map(P::InitializeWorldBorder))?
                }
                cb::id::WORLD_BORDER_CENTER => d(raw.decode_as().map(P::WorldBorderCenter))?,
                cb::id::WORLD_BORDER_LERP_SIZE => d(raw.decode_as().map(P::WorldBorderLerpSize))?,
                cb::id::WORLD_BORDER_SIZE => d(raw.decode_as().map(P::WorldBorderSize))?,
                cb::id::WORLD_BORDER_WARNING_DELAY => {
                    d(raw.decode_as().map(P::WorldBorderWarningDelay))?
                }
                cb::id::WORLD_BORDER_WARNING_REACH => {
                    d(raw.decode_as().map(P::WorldBorderWarningReach))?
                }
                cb::id::TILE_ENTITY_DATA => d(raw.decode_as().map(P::TileEntityData))?,
                _ => return Ok(()),
            };
            self.world.handle(&p)
        };
        if matches!(raw.id, cb::id::LOGIN | cb::id::RESPAWN) {
            self.sync_level();
            // A new ClientLevel (join; respawn into another dimension): a new prediction
            // handler, no block entities, game time 0 until the server sends it.
            if raw.id == cb::id::LOGIN || matches!(applied, Ok(ghast_world::Applied::Changed)) {
                self.predictions.clear();
                self.pistons.clear();
                self.piston_carry.clear();
                self.piston_clock = (0, self.player.age);
                self.player_section = None;
                self.section_moves.clear();
            }
        }
        if matches!(raw.id, cb::id::BLOCK_CHANGE | cb::id::MULTI_BLOCK_CHANGE) {
            self.prune_block_entities();
        }
        applied?;
        Ok(())
    }

    fn registry_data(&mut self, raw: &RawPacket) {
        match raw.decode_as::<super::proto::configuration::clientbound::RegistryData>() {
            Ok(p) => {
                self.world.apply_registry_data(&p);
            }
            Err(e) => log::warn!("bad registry_data packet: {e}"),
        }
    }

    fn day_clock(&self) -> Option<i32> {
        self.world.day_clock()
    }

    fn modern_inputs(&self) -> bool {
        true
    }

    fn held_use_inputs(&mut self, inv: &mut ghast_inventory::Inventory) {
        // EnchantmentHelper.getTridentSpinAttackStrength through the synced registry (None:
        // not computable -> no riptide). Only tridents are looked at.
        let trident = |s: Option<&ghast_inventory::Stack>| {
            s.filter(|s| super::inv::item_name(s.id()) == Some("trident"))
                .cloned()
        };
        let hands = [trident(inv.held()), trident(inv.offhand())];
        for (k, s) in hands.into_iter().enumerate() {
            self.riptide[k] = s
                .and_then(|s| super::inv_trident_strength(inv, &s))
                .unwrap_or(0.0);
        }
        // Riptide works in rain only where the biome rains: keep biomes from now on.
        if self.riptide.iter().any(|&r| r > 0.0) && !self.world.config().biomes {
            self.world.set_biomes(true);
        }
    }

    fn pre_tick_wanted(&self) -> bool {
        self.ext.rocket_count() > 0
    }

    fn release_succeeded(&self) -> bool {
        self.release_ok
    }

    fn item_use_facts(
        &self,
        stack: &ghast_inventory::Stack,
        off_hand: bool,
        mut held: HeldItem,
    ) -> HeldItem {
        // getUseDuration > 0; food only below a full bar unless can_always_eat.
        if let Some(u) = super::inv::item_use(stack) {
            held.usable = u.duration.is_none_or(|d| d > 0);
            held.food = u.food.is_some();
            held.always_edible = u.food.is_some_and(|f| f.can_always_eat);
        }
        if !off_hand {
            super::stack_tool(stack, &mut held);
        }
        // FireworkRocketItem.use: SUCCESS (the server spawns the boosting rocket) only while
        // gliding; otherwise PASS.
        // TridentItem.use: with riptide only in water or rain (else FAIL: no use state).
        if self.riptide[usize::from(off_hand)] > 0.0
            && super::inv::item_name(stack.id()) == Some("trident")
        {
            held.usable = held.usable && self.wet();
        }
        // (the thrown items' SUCCESS is set for a right click: `engine::items::use_equips`)
        held.swing_on_use |=
            self.ext.fall_flying && super::inv::item_name(stack.id()) == Some("firework_rocket");
        held
    }

    fn pre_tick(&mut self, inv: &ghast_inventory::Inventory, t: &crate::sim::PreTick) -> bool {
        if t.controls.jump || self.ext.rocket_count() > 0 {
            self.ext_inputs(inv, t.controls);
        }
        if let Some(released) = t.released {
            self.release_ok = self.release_use(inv, released, t.look, t.creative);
        }
        self.use_effects = None;
        let Some((off, id)) = t.using else {
            return true;
        };
        // updatingUsingItem: the used hand must still hold the same item (useItem follows it).
        let s = if off { inv.offhand() } else { inv.held() };
        let Some(s) = s.filter(|s| i64::from(s.id()) == i64::from(id)) else {
            return false;
        };
        self.use_effects = super::inv::item_use(s).map(|u| (u.can_sprint, u.speed_multiplier));
        true
    }

    fn gliding(&self) -> bool {
        self.ext.fall_flying
    }

    fn weather(&mut self, reason: u8, value: f32) {
        // ClientPacketListener.handleGameEvent: START_RAINING sets the rain level to 0 (the
        // server then raises it with RAIN_LEVEL_CHANGE), STOP_RAINING to 1, RAIN_LEVEL_CHANGE
        // to the value.
        self.rain_level = match reason {
            1 => 0.0,
            2 => 1.0,
            _ => value,
        };
    }

    fn mount_info(&self, entity_id: i32) -> Option<(i32, bool, bool)> {
        let m = self.own.mounts.iter().find(|m| m.id == entity_id)?;
        let (saddle, body) = m.slots(EntityIds::get());
        Some((m.ty, saddle, body))
    }

    #[cfg(all(test, feature = "v1_8", feature = "v1_16_5"))]
    fn test_set_modern(&mut self, p: modern::PlayerState, x: modern::PlayerExt) {
        let level = self.player.level;
        self.player = p;
        self.player.level = level;
        self.ext = x;
        self.ext_active = true;
        self.old_pos = p.pos;
        self.gate = modern::LoadGate::loaded();
    }

    #[cfg(all(test, feature = "v1_8", feature = "v1_16_5"))]
    fn test_shared_flags(&self) -> u8 {
        self.ext.shared_flags(&self.player)
    }

    #[cfg(all(test, feature = "v1_8", feature = "v1_16_5"))]
    fn test_set_own_id(&mut self, id: i32) {
        self.own.id = id;
    }

    fn set_main_arm_left(&mut self, left: bool) {
        self.own.main_arm_left = left;
    }

    fn drop_level(&mut self) {
        // ClientPacketListener.handleConfigurationStart → clearClientLevel: no level, no
        // entities until the next login (which enters a new level from the new registries).
        self.world.clear();
        self.session = SessionPackets::default();
        self.updates.list.clear();
        self.updates.dropped = 0;
        // The next play listener starts with an empty player list and an empty scoreboard.
        if let Some(t) = &mut self.entities {
            *t = super::entity::Tracker::new(t.config());
        }
        if let Some(t) = &mut self.teams {
            t.clear();
        }
        self.reset_player();
    }

    fn reset_player(&mut self) {
        if let Some(r) = &mut self.rec {
            r.new_player();
        }
        // A fresh LocalPlayer; abilities and food are sent again by the server, the level
        // stays (attributes are re-sent too).
        let abilities = self.player.abilities;
        let food = self.player.food_level;
        let level = self.player.level;
        // The game time goes on; the clock counts from the new player's age 0.
        self.piston_clock = (self.game_time().wrapping_add(1), 0);
        self.player = modern::PlayerState::new([0.0; 3], 0.0, 0.0);
        // A new LocalPlayer: not gliding, no rockets attached, default attributes.
        self.ext = modern::PlayerExt::default();
        self.ext_active = false;
        self.movement_attributes = false;
        self.player.abilities = abilities;
        self.player.food_level = food;
        self.player.level = level;
        self.mining = mining_attributes();
        self.ranges = range_attributes();
        self.old_pos = [0.0; 3];
        // handleLogin / handleRespawn: wait for the level again.
        self.gate = modern::LoadGate::waiting();
        self.server_flags = None;
        self.absorption_dirty |= self.absorption != 0.0;
        self.absorption = 0.0;
        self.air = None;
        self.frozen = 0;
        // (news of the old player's sleep the engine has not taken yet are not the new one's)
        self.sleep = None;
        self.set_bed(None);
        self.respawned_asleep = false;
        // A new player entity: its piston move budget starts over.
        self.pistons.reset_player();
        self.piston_uncertain_at = None;
        self.sync_level();
    }

    fn respawn_player(&mut self, keep: u8) {
        // ClientPacketListener.handleRespawn: KEEP_ATTRIBUTE_MODIFIERS (1) keeps the attributes,
        // KEEP_ENTITY_DATA (2) the last sent input and sprinting, the entity data (the shared and
        // living flags, the pose, the air, the absorption, the sleeping position) and the motion;
        // the engine keeps the look. The rest is a new player.
        let old = self.player;
        let old_mining = self.mining;
        let old_ranges = self.ranges;
        let old_moves = (self.ext.attributes, self.movement_attributes);
        let old_flags = (self.server_flags, self.absorption, self.air, self.frozen);
        let old_data = (self.ext.fall_flying, self.ext.spin_attack);
        let bed = self.bed;
        self.reset_player();
        // The new LocalPlayer's FoodData starts full (20) whatever is kept; the server's health
        // update brings the real level (as on the legacy versions, oracle
        // `respawn_hungry_sprinting`).
        self.player.food_level = 20;
        if keep & 2 != 0 {
            let p = &mut self.player;
            p.sent.input = old.sent.input;
            p.sent.sprinting = old.sent.sprinting;
            // The flag only: the sprint modifier is an attribute's (keep bit 1).
            p.sprinting = old.sprinting;
            p.swimming = old.swimming;
            p.vel = old.vel;
            // Before the attributes, as in vanilla: at the default scale until the next tick.
            p.set_pose(old.pose);
            (self.ext.fall_flying, self.ext.spin_attack) = old_data;
            self.ext_active |= old_data.0 || old_data.1 || bed.is_some();
            if bed.is_some() {
                // a sleeper sleeps on, its timer from 0 (`take_sleep`: its first tick)
                self.ext.sleeping = true;
                self.set_bed(bed);
                self.sleep = Some(bed);
                self.respawned_asleep = true;
                self.news = true;
            }
            (self.server_flags, self.absorption, self.air, self.frozen) = old_flags;
            self.absorption_dirty = true;
        }
        if keep & 1 != 0 {
            self.player.attributes = old.attributes;
            // `assignAllValues` marks them changed: the next tick sizes the box by the scale (a
            // server that never sent one has no instance to mark).
            self.player.scale_dirty = self.player.scale() != 1.0;
            (self.ext.attributes, self.movement_attributes) = old_moves;
            self.ext_active |= self.movement_attributes;
            self.mining = old_mining;
            self.ranges = old_ranges;
        } else {
            // Without it `AttributeMap.assignBaseValues`: the base values stay, the modifiers
            // go (`setBaseValue` of every instance the old player had).
            use modern::AttributeKind as K;
            let mut old_attributes = old.attributes;
            for k in [
                K::MovementSpeed,
                K::StepHeight,
                K::Gravity,
                K::JumpStrength,
                K::SneakingSpeed,
                K::MovementEfficiency,
                K::WaterMovementEfficiency,
                K::Scale,
                K::SafeFallDistance,
            ] {
                let base = old_attributes.get_mut(k).base();
                if base.to_bits() != self.player.attributes.get_mut(k).base().to_bits() {
                    self.player.apply_attribute(k, base, &[]);
                }
            }
            let (mut old_ext, _) = old_moves;
            for name in ["friction_modifier", "air_drag_modifier", "bounciness"] {
                if let (Some(a), Some(o)) =
                    (self.ext.attributes.get_mut(name), old_ext.get_mut(name))
                {
                    a.set_base(o.base());
                }
            }
            self.refresh_movement_attributes();
            for (a, o) in self.mining.iter_mut().zip(&old_mining) {
                a.set_base(o.base());
            }
            for (a, o) in self.ranges.iter_mut().zip(&old_ranges) {
                a.set_base(o.base());
            }
        }
    }

    fn teleport(&mut self, pose: &mut Pose, t: &Teleport) {
        if self.riding.is_some() {
            // handleMovePlayer: a passenger keeps its position and look (`!isPassenger()`);
            // the answer carries the current pose.
            return;
        }
        // The engine keeps the look (its rotation may have moved it since the last tick).
        self.player.yaw = pose.yaw;
        self.player.pitch = pose.pitch;
        // handleMovePlayer: the old position follows the teleport (relative axes keep their
        // offset from it).
        let before = self.player.pos;
        // The rule set's sine table turns a rotated delta (26.4 rounds the index).
        let _reply = self.player.apply_teleport_in::<Rules>(
            [t.x, t.y, t.z],
            [t.delta.x, t.delta.y, t.delta.z],
            t.yaw,
            t.pitch,
            t.relative,
        );
        if let Some(r) = &mut self.rec {
            // The engine answers with the pose the player took (`sync_pose_26` below).
            let p = &self.player;
            r.teleport_modern(
                [t.x, t.y, t.z],
                [t.delta.x, t.delta.y, t.delta.z],
                t.yaw,
                t.pitch,
                t.relative as i32,
                t.teleport_id,
                (p.pos, p.yaw, p.pitch),
                GAME.caps().teleport_confirm_pose,
            );
        }
        let now = self.player.pos;
        for (i, old) in self.old_pos.iter_mut().enumerate() {
            *old = if t.relative & (1 << i) != 0 {
                *old + (now[i] - before[i])
            } else {
                now[i]
            };
        }
        sync_pose_26(pose, &self.player);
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
        // FoodData.add: clamp(food + points, 0, 20)
        self.player.food_level = (self.player.food_level + points).clamp(0, 20);
    }

    fn food_nutrition(&self, stack: &ghast_inventory::Stack) -> Option<i32> {
        super::inv::item_use(stack).and_then(|u| u.food.map(|f| f.nutrition))
    }

    fn velocity(&mut self, v: Vec3, add: bool) {
        if let Some(r) = &mut self.rec {
            if add {
                r.note("explosion push not representable");
            } else {
                r.motion([v.x, v.y, v.z]);
            }
        }
        let p = &mut self.player;
        if add {
            // An explosion's push (26.1 – 26.3 handleExplode, 26.4 handleAddEntityMotion): the
            // motion plus the impulse, without the finite check of a set motion.
            p.add_entity_motion([v.x, v.y, v.z]);
        } else {
            p.apply_velocity([v.x, v.y, v.z]);
        }
    }

    fn movement_speed(&mut self, base: f64, modifiers: &[(u128, f64, u8)]) {
        // Modern attributes arrive as [`Sim::attributes`].
        let _ = (base, modifiers);
    }

    fn entity_attributes(&mut self, entity_id: i32, attributes: &[AttributeUpdate]) {
        let Some(k) = self.own.mounts.iter().position(|m| m.id == entity_id) else {
            return;
        };
        let m = &mut self.own.mounts[k];
        for a in attributes {
            // The latest entry of each attribute replaces the earlier one.
            m.attrs.retain(|b| b.name != a.name);
            m.attrs.push(a.clone());
        }
        if let Some(Riding::Mount { id, mount, .. }) = &mut self.riding
            && *id == entity_id
        {
            for a in attributes {
                let mods: Vec<(ModifierId, f64, u8)> = a
                    .modifiers
                    .iter()
                    .map(|(id, amount, op)| (ModifierId::new(id), *amount, *op as u8))
                    .collect();
                mount.apply_attribute(a.name, a.base, &mods);
            }
        }
    }

    fn attributes(&mut self, attributes: &[AttributeUpdate]) {
        for a in attributes {
            // The engine's (the attack strength and knockback, the HUD), not movement.
            if matches!(
                a.name,
                "attack_speed" | "attack_knockback" | "max_health" | "armor"
            ) {
                continue;
            }
            if let Some(r) = &mut self.rec {
                let mods = a
                    .modifiers
                    .iter()
                    .map(|(id, amount, op)| (id.to_string(), *amount, *op))
                    .collect();
                r.attribute(a.name, a.base, mods);
            }
            let mods: Vec<(ModifierId, f64, u8)> = a
                .modifiers
                .iter()
                .map(|(id, amount, op)| (ModifierId::new(id), *amount, *op as u8))
                .collect();
            let mining = match a.name {
                "mining_efficiency" => Some(0),
                "block_break_speed" => Some(1),
                "submerged_mining_speed" => Some(2),
                _ => None,
            };
            let range = match a.name {
                "block_interaction_range" => Some(0),
                "entity_interaction_range" => Some(1),
                _ => None,
            };
            if let Some(m) = self.ext.attributes.get_mut(a.name) {
                m.apply_packet(a.base, &mods);
                self.refresh_movement_attributes();
            } else if let Some(i) = mining {
                self.mining[i].apply_packet(a.base, &mods);
            } else if let Some(i) = range {
                self.ranges[i].apply_packet(a.base, &mods);
            } else if let Some(kind) = AttributeKind::from_name(a.name) {
                self.player.apply_attribute(kind, a.base, &mods);
            }
        }
    }

    fn status_effects(&mut self, effects: &std::collections::BTreeMap<i32, i16>) {
        // The engine keeps classic 1-based effect numbers (the version's `minecraft:mob_effect`
        // registry id + 1).
        if let Some(r) = &mut self.rec {
            r.effects(effects);
        }
        use super::effects as fx;
        let e = &mut self.player.effects;
        e.jump_boost = effects.get(&fx::JUMP_BOOST).map(|a| i32::from(*a));
        e.blindness = effects.contains_key(&fx::BLINDNESS);
        e.levitation = effects.get(&fx::LEVITATION).map(|a| i32::from(*a));
        e.slow_falling = effects.contains_key(&fx::SLOW_FALLING);
        e.dolphins_grace = effects.contains_key(&fx::DOLPHINS_GRACE);
        e.weaving = effects.contains_key(&fx::WEAVING);
        self.conduit_power = effects.get(&fx::CONDUIT_POWER).map(|a| i32::from(*a));
    }

    fn boots(&mut self, depth_strider: u8, soul_speed: u8) {
        // Depth strider and soul speed arrive as attributes.
        let _ = (depth_strider, soul_speed);
    }

    #[inline]
    fn hand_items(&mut self, inv: &mut ghast_inventory::Inventory) {
        if !inv.take_player_touched() {
            return;
        }
        let hands = [inv.held().map(|s| s.id()), inv.offhand().map(|s| s.id())];
        if self.own.hands != hands {
            self.hands_changed(hands);
        }
    }

    fn feet_item(&mut self, id: Option<i32>) {
        let leather = super::data::Item::from_name("leather_boots");
        self.player.leather_boots = id
            .and_then(|i| u16::try_from(i).ok())
            .and_then(super::data::Item::from_id)
            == leather;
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
            horizontal_collision: p.sent.horizontal_collision,
            ticks_since_pos: p.sent.position_reminder,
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
        p.sent.horizontal_collision = before.horizontal_collision;
        p.sent.position_reminder = before.ticks_since_pos;
    }

    fn modern_player(&self) -> Option<&modern::PlayerState> {
        Some(&self.player)
    }

    fn air_supply(&self) -> Option<i32> {
        self.air
    }

    fn frozen_ticks(&self) -> i32 {
        self.frozen
    }

    fn set_flying(&mut self, flying: bool, out: &mut Vec<Outbound>) {
        let a = &mut self.player.abilities;
        if a.flying == flying || (flying && !a.allow_flying) {
            return;
        }
        a.flying = flying;
        let a = *a;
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

    fn attack_hurts(&self, e: &ghast_entity::Entity) -> bool {
        // 26.x `hurtClient`: `RemotePlayer`, every `VehicleEntity` (boats, rafts, minecarts),
        // the end crystal, the shulker bullet. Hanging entities (paintings, item frames, leash
        // knots) are skipped by `skipAttackInteraction`; the fireball and the wind charges are
        // deflected (`REDIRECTABLE_PROJECTILE`); everything else is `false`.
        if e.is_player() {
            return true;
        }
        super::entity::info(e.entity_type()).is_some_and(|i| {
            let n = i.name;
            matches!(n, "end_crystal" | "shulker_bullet")
                || n.ends_with("_boat")
                || n.ends_with("_raft")
                || n.ends_with("minecart")
        })
    }

    fn attack_slow(&mut self, _target: i32, _yaw: f32, knockback: i32, sprint_bonus: bool) {
        let p = &mut self.player;
        if crate::sim::attack_knockback_applies(knockback, p.sprinting, sprint_bonus) {
            // Player.causeExtraKnockback: `setDeltaMovement(getDeltaMovement().multiply(0.6,
            // 1.0, 0.6))`, `setSprinting(false)`.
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

    fn take_living_flags(&mut self) -> Option<u8> {
        // Tested before taking: no store on the plain tick.
        self.living_flags?;
        self.living_flags.take()
    }

    fn wake_up(&mut self) {
        self.wake_up_now();
    }

    fn take_sleep(&mut self, pose: &mut Pose) -> Option<Option<ghast_protocol::BlockPos>> {
        // Tested before taking: no store on the plain tick.
        self.sleep?;
        let s = self.sleep.take()?;
        if let Some(b) = s {
            // `LivingEntity.baseTick` of the player's first tick: setPosToBed, and without a bed
            // there (26.3+) stopSleeping.
            if std::mem::take(&mut self.respawned_asleep) && !self.set_pos_to_bed(b) {
                self.ext.sleeping = false;
                self.set_bed(None);
                self.player.set_pose(modern::Pose::Standing);
                return None;
            }
            let [x, y, z] = self.player.pos;
            pose.pos = Vec3::new(x, y, z);
        }
        Some(s)
    }

    #[inline(always)]
    fn has_news(&self) -> bool {
        self.news
    }

    #[inline(always)]
    fn take_news(&mut self, pose: &mut Pose) -> Option<Option<ghast_protocol::BlockPos>> {
        // One test on the plain tick: `news` is set with `sleep` and `look_snap`.
        if !self.news {
            return None;
        }
        self.take_news_cold(pose)
    }

    #[inline(always)]
    fn take_look_snap(&mut self, pose: &mut Pose) -> bool {
        // Tested before taking: no store on the plain tick.
        let Some((yaw, pitch)) = self.look_snap else {
            return false;
        };
        self.look_snap = None;
        pose.yaw = yaw;
        pose.pitch = pitch;
        true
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

    fn eye_height(&self) -> Option<f64> {
        // asleep: the sleeping pose's 0.2 (the other poses: the engine's standing / crouching)
        self.ext
            .sleeping
            .then(|| f64::from(self.player.dims.eye_height))
    }

    fn awake_eye_height(&self) -> Option<f64> {
        None
    }

    fn velocity_now(&self) -> Vec3 {
        let v = self.player.vel;
        Vec3::new(v[0], v[1], v[2])
    }

    fn world_packet_ids(&self) -> Vec<i32> {
        use super::proto::play::clientbound as cb;
        // Our own entity data and attached rockets (gliding), decoded only when they concern us.
        let own = [
            cb::id::ENTITY_METADATA,
            cb::id::SPAWN_ENTITY,
            cb::id::ENTITY_DESTROY,
            // The vehicle the player rides.
            cb::id::SET_PASSENGERS,
            cb::id::VEHICLE_MOVE,
            // block_changed_ack: the server's answer to the client's block predictions.
            cb::id::ACKNOWLEDGE_PLAYER_DIGGING,
            // Pistons: the client moves the blocks itself; the game time limits their moves.
            cb::id::BLOCK_ACTION,
            cb::id::UPDATE_TIME,
        ];
        // Moves of the boats the player may board, only while some are known without the
        // tracker (entity moves are frequent: not decoded otherwise).
        let boats: &[i32] = if self.entities.is_none() && self.vehicles.is_some() {
            &[
                cb::id::ENTITY_TELEPORT,
                cb::id::SYNC_ENTITY_POSITION,
                cb::id::REL_ENTITY_MOVE,
                cb::id::ENTITY_MOVE_LOOK,
                cb::id::ENTITY_LOOK,
                // The motion of the mounts (what a boarding starts from).
                cb::id::ENTITY_VELOCITY,
            ]
        } else {
            &[]
        };
        // The saddles of the mounts the player may ride.
        let saddles: &[i32] = if self.own.mounts.is_empty() {
            &[]
        } else {
            &[cb::id::ENTITY_EQUIPMENT]
        };
        // Asleep: the server's wake-up.
        let wake = self.bed.map(|_| cb::id::ANIMATION);
        self.world
            .packet_ids()
            .chain(own)
            .chain(boats.iter().copied())
            .chain(saddles.iter().copied())
            .chain(wake)
            .collect()
    }

    fn in_nether_portal(&self) -> bool {
        self.portal_cooldown <= 0 && self.touches_portal()
    }

    #[cfg(test)]
    fn test_portal_cooldown(&mut self, ticks: i32) {
        self.portal_cooldown = ticks;
    }

    fn take_reply(&mut self) -> Option<Outbound> {
        self.reply.take()
    }

    fn take_filter_dirty(&mut self) -> bool {
        std::mem::take(&mut self.filter_dirty)
    }

    fn mount_jump(&self) -> Option<crate::common::MountJump> {
        let Some(Riding::Mount { mount, .. }) = self.riding.as_ref() else {
            return None;
        };
        let (ticks, bar) = self.ext.jump_riding();
        let dash_cooldown = match mount.kind() {
            modern::MountKind::Camel | modern::MountKind::CamelHusk => mount.camel().0,
            modern::MountKind::Nautilus | modern::MountKind::ZombieNautilus => mount.dash().1,
            _ => 0,
        };
        Some(crate::common::MountJump {
            bar,
            ticks,
            dash_cooldown,
        })
    }

    fn vehicle(&self) -> Option<crate::common::Vehicle> {
        match self.riding.as_ref()? {
            Riding::Seat { id } => {
                let e = self.vehicle_tracker()?.get(*id)?;
                let [x, y, z] = e.position();
                Some(crate::common::Vehicle {
                    entity_id: *id,
                    pos: Vec3::new(x, y, z),
                    yaw: e.yaw(),
                    pitch: e.pitch(),
                    on_ground: e.on_ground(),
                    controlled: false,
                })
            }
            Riding::Boat { id, boat, .. } => {
                let [x, y, z] = boat.pos();
                Some(crate::common::Vehicle {
                    entity_id: *id,
                    pos: Vec3::new(x, y, z),
                    yaw: boat.yaw(),
                    pitch: boat.pitch(),
                    on_ground: boat.on_ground(),
                    // The first passenger steers (behind someone else: the server moves it).
                    controlled: boat.controlled(),
                })
            }
            Riding::Mount { id, mount, .. } => {
                let [x, y, z] = mount.pos();
                Some(crate::common::Vehicle {
                    entity_id: *id,
                    pos: Vec3::new(x, y, z),
                    yaw: mount.yaw(),
                    pitch: mount.pitch(),
                    on_ground: mount.on_ground(),
                    controlled: mount.controlled(),
                })
            }
        }
    }

    fn entity_config(&self) -> Option<ghast_entity::Config> {
        self.entities.as_ref().map(|t| t.config())
    }

    fn set_entities(&mut self, config: Option<ghast_entity::Config>) {
        // The mounts' client motion (what a boarding starts from).
        let config = config.map(|c| c.with_motion_types(EntityIds::motion_types()));
        if self.entity_config() == config {
            return;
        }
        self.entities = config.map(|c| {
            let mut t = super::entity::Tracker::new(c);
            self.session.replay(|r| {
                if let Err(e) = t.apply(r) {
                    log::debug!("entity tracker: session packet 0x{:02x}: {e}", r.id);
                }
            });
            // The columns already loaded tick their entities.
            for (c, _) in self.world.columns().iter() {
                t.mark_column_loaded(c.x, c.z);
            }
            t
        });
        // Teams sent before tracking started are not known (all pushes then allowed).
        self.teams = self.entities.is_some().then(Box::default);
        // A new tracker starts empty: so do the simulated entities.
        if let Some(n) = &mut self.nonliving {
            n.clear();
        }
        if self.fishing.gone() {
            self.filter_dirty = true;
        }
        // The tracker knows the boats from now on (it starts empty: boats spawned before are
        // known again once the server resends them).
        if self.entities.is_some() && self.vehicles.take().is_some() {
            self.filter_dirty = true;
        }
    }

    fn entity_packet_ids(&self) -> Vec<i32> {
        self.entities
            .as_ref()
            .map(|t| {
                t.packet_ids()
                    .chain([super::proto::play::clientbound::id::TEAMS])
                    .chain(self.nonliving_packet_ids().iter().copied())
                    .chain(self.fishing_packet_ids().iter().copied())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn pick_margin(&self, e: &ghast_entity::Entity) -> Option<f32> {
        let t = self.entities.as_ref()?;
        t.pickable(e).then(|| super::entity::pick_radius(e))
    }

    fn sign_at(&self, pos: ghast_protocol::BlockPos) -> Option<bool> {
        // `SignBlockEntity` (standing, wall, hanging and wall hanging signs: `*_sign`)
        self.state(pos.x, pos.y, pos.z)
            .map(|s| s.block().name().ends_with("_sign"))
    }

    fn block_interaction_range(&self) -> f64 {
        self.ranges[0].value()
    }

    fn entity_interaction_range(&self) -> f64 {
        self.ranges[1].value()
    }

    fn attack_range_crosshair(
        &self,
        q: &PickQuery<'_>,
        (min, max, margin): (f32, f32, f32),
    ) -> Option<Crosshair> {
        use super::pick;
        let held_block = q
            .held
            .and_then(super::data::Item::from_id)
            .and_then(super::data::Item::block);
        let p = &self.player;
        let eye = pick::eye_position(p.pos, self.old_pos, p.dims.eye_height);
        let t =
            self.attack_range_target(q, eye, held_block, self.ranges[0].value(), min, max, margin)?;
        Some(modern_crosshair(t, eye))
    }

    fn air_use(&self, q: &crate::sim::predict::AirQuery<'_>) -> crate::sim::predict::AirAnswer {
        self.air_use_26(q)
    }

    fn level_load_start(&mut self) {
        self.gate.level_chunks_load_start();
    }

    fn player_alive(&mut self, alive: bool) {
        self.gate.player_alive(alive);
    }

    fn load_gate_tick(&mut self, section_compiled: bool, timed_out: bool) -> bool {
        if timed_out {
            self.gate.time_out();
        }
        self.gate.tick(&self.player, section_compiled)
    }

    fn tick_unloaded(&mut self) {
        // LoadGate::step before the gate: only the entity tick counter.
        self.player.age += 1;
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

    fn entity_event(&mut self, entity_id: i32, status: i8) {
        // FishingHook.handleEntityEvent(31): a hook on our player pulls it.
        if status == 31 {
            self.bobber_pull(entity_id);
        }
        // 26.3 AbstractBoat.handleEntityEvent: BOAT_SINK (71) / BOAT_LAUNCH (72) move the boat
        // the client simulates (no earlier server sends these numbers).
        if let (71 | 72, Some(Riding::Boat { id, boat, .. })) = (status, &mut self.riding)
            && *id == entity_id
        {
            boat.bubble_column_event(status == 71);
        }
    }

    #[inline]
    fn send_changes(&mut self, entity_id: i32, out: &mut Vec<Outbound>) {
        // Only 26.3 defers packets: the const folds the check away for 26.1 / 26.2.
        if <Rules as modern::Rules>::SEND_AFTER_ENTITIES && std::mem::take(&mut self.send_due) {
            push_packets(&self.packets, entity_id, out);
        }
    }

    fn tick_entities(&mut self, pose: &mut Pose) {
        // ClientLevel.tickEntities; a moved interpolation target must be free of blocks and
        // the border (Level.noCollision without the entity part).
        // (one test for the non-living entities' physics: their ticks wrap the trackers')
        let tracking = if self.nonliving.is_some() {
            self.tick_trackers_nonliving()
        } else {
            self.tick_trackers()
        };
        if tracking {
            self.track_player_section();
            // our bobber (only with a tracker: `set_entities` drops it)
            if self.fishing.active() {
                self.tick_fishing();
            }
        }
        self.check_parked();
        if self.left_mount.is_some() {
            self.tick_left_mount();
        }
        if std::mem::take(&mut self.around.player_ticked)
            && (self.entities.is_some() || self.parked.is_some())
        {
            self.push_player(pose, false);
            // 26.3: a tick that left its packets for a shulker near the player sends them now
            // (no lid or moving block was out: those ticks take the piston path).
            if <Rules as modern::Rules>::SEND_AFTER_ENTITIES && self.shulker_step {
                self.send_after_shulkers(pose);
            }
        }
        self.around.pre.clear();
        // Level.tickBlockEntities: the moving blocks after every entity.
        if !self.pistons.is_empty() {
            self.tick_piston_phase(pose);
        }
        // ClientLevel.tick: the world border steps after the entities (the player included),
        // then the game time (`piston_clock` counts on with the player's ticks).
        self.world.tick();
    }

    fn crosshair_target(&self, q: &PickQuery<'_>) -> Crosshair {
        // The oracle-verified LocalPlayer.pick: block ray to the longer range, then the
        // entity ray, each filtered to its range attribute.
        use super::pick;
        let held_block = q
            .held
            .and_then(super::data::Item::from_id)
            .and_then(super::data::Item::block);
        let eye = if q.now {
            let p = &self.player;
            pick::eye_position(p.pos, self.old_pos, p.dims.eye_height)
        } else {
            [q.eyes.x, q.eyes.y, q.eyes.z]
        };
        let view = pick::view_vector(q.rotation.0, q.rotation.1);
        let (block_range, entity_range) = (self.ranges[0].value(), self.ranges[1].value());
        if q.entities.is_empty() {
            // pick_target without entities is the block pick.
            let hit = pick::pick(
                &self.world,
                eye,
                view,
                block_range,
                entity_range,
                held_block,
            );
            return Crosshair::Block(block_hit(&hit, eye));
        }
        let t = pick::pick_target(
            &self.world,
            &q.player_bb,
            eye,
            view,
            block_range,
            entity_range,
            held_block,
            q.entities,
        );
        modern_crosshair(t, eye)
    }

    fn predict_air(&mut self, x: i32, y: i32, z: i32) {
        self.world.set_block_state(x, y, z, BlockState::AIR);
    }

    fn predictions_pending(&self) -> bool {
        !self.predictions.is_empty()
    }

    fn dig_sent(
        &mut self,
        pos: BlockPos,
        _status: crate::common::DigStatus,
        broken: bool,
        sequence: i32,
        player: Vec3,
    ) {
        if !broken {
            return;
        }
        // MultiPlayerGameMode.destroyBlock (nothing for air), ClientLevel.setBlock while
        // predicting: the block's state before is the server's until the ack.
        let Some(old) = self.world.block_state(pos.x, pos.y, pos.z) else {
            return;
        };
        if old.is_air() {
            return;
        }
        if self
            .world
            .set_block_state(pos.x, pos.y, pos.z, fluid_left_behind(old))
        {
            log::debug!("predicted the break of {old} at {pos:?} (sequence {sequence})");
            self.predictions
                .retain(pos, old, sequence, [player.x, player.y, player.z]);
        }
    }

    fn hands_busy(&self) -> bool {
        matches!(self.riding, Some(Riding::Boat { busy: true, .. }))
    }

    fn can_destroy(&self, held: &ghast_inventory::Stack, pos: BlockPos) -> bool {
        self.state(pos.x, pos.y, pos.z)
            .is_none_or(|s| super::adventure::can_break(held, s))
    }

    fn place_rules(
        &self,
        q: &crate::sim::predict::PlaceQuery<'_>,
    ) -> crate::sim::predict::PlaceRules {
        self.modern_place_rules(q)
    }

    fn place_sent(&mut self, p: &crate::sim::predict::PlaceSent<'_>) -> bool {
        // BlockItem.place, a door, trapdoor or gate the click opens, or what the item does to the block
        let (placed, toggled) = (self.plain_placement(p), self.toggled(p));
        let (worked, uses_one) = self.worked(p);
        // ClientLevel.setBlock while predicting keeps the server's state.
        let mut set = |at: BlockPos, state: BlockState| {
            let Some(old) = self.world.block_state(at.x, at.y, at.z) else {
                return false;
            };
            if !self.world.set_block_state(at.x, at.y, at.z, state) {
                return false;
            }
            log::debug!("predicted {state} at {at:?} (sequence {})", p.sequence);
            self.predictions
                .retain(at, old, p.sequence, [p.player.x, p.player.y, p.player.z]);
            true
        };
        if let Some((at, state)) = placed {
            return set(at, state);
        }
        for (at, state) in toggled.into_iter().chain(worked).flatten() {
            set(at, state);
        }
        uses_one
    }

    #[cfg(test)]
    fn set_player_pos(&mut self, p: Vec3) {
        self.player.set_pos(p.x, p.y, p.z);
    }

    fn teleport_sequence(&mut self, sequence: Option<i32>) {
        self.predictions.on_teleport(sequence.unwrap_or(0));
    }

    fn take_snap(&mut self) -> Option<Vec3> {
        if !std::mem::take(&mut self.snapped) {
            return None;
        }
        let p = self.player.pos;
        Some(Vec3::new(p[0], p[1], p[2]))
    }

    fn held_item(&self, id: u16, count: u8, efficiency: u8) -> HeldItem {
        held_item_facts(id, count, efficiency)
    }

    fn chunk_batch_start(&mut self, now_nanos: i64) {
        self.world.on_chunk_batch_start(now_nanos);
    }

    fn chunk_batch_finished(&mut self, batch_size: i32, now_nanos: i64) -> f32 {
        self.world.on_chunk_batch_finished(batch_size, now_nanos)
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
        if self.portal_cooldown > 0 {
            self.count_portal_cooldown();
        }
        self.player.use_effects = if using_item {
            self.use_effects()
        } else {
            modern::UseEffects::default()
        };
        // Entity.setOldPosAndRot at the start of the entity tick.
        self.old_pos = self.player.pos;
        if self.rec.is_some() {
            self.record_start();
        }
        if self.entities.is_some() {
            self.tick_before_player(pose);
        }
        if let Some(Riding::Seat { id }) = self.riding {
            // The vehicle ticks before its passenger: its position after this tick.
            let (world, level) = (&self.world, &self.player.level);
            let t = match (&mut self.entities, &mut self.vehicles) {
                (Some(t), _) => Some(t),
                (None, Some(v)) => Some(&mut **v),
                _ => None,
            };
            let pos = t.and_then(|t| t.tick_early(id, |e, bb| block_free(world, level, e, bb)));
            if let Some(pos) = pos {
                if self.entities.is_some() {
                    collect_colliders(
                        self.entities.as_ref(),
                        None,
                        &self.player,
                        Some(id),
                        &mut self.around.boxes,
                        &mut Vec::new(),
                        &self.own.mounts,
                    );
                } else {
                    self.around.boxes.clear();
                }
                let p = &mut self.player;
                let view = self
                    .world
                    .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
                let around = modern::Surroundings::new().with_entities(&self.around.boxes);
                let seat = modern::Seat::new(pos, modern::Seat::MINECART);
                modern::tick_passenger::<Rules, _>(
                    p,
                    &mut self.ext,
                    &around,
                    &seat,
                    &input,
                    &view,
                    &mut self.packets,
                );
                if self.rec.is_some() {
                    self.record_tick(&input, Some("riding not representable"));
                }
                push_packets(&self.packets, entity_id, out);
                sync_pose_26(pose, &self.player);
                return;
            }
            // The vehicle is not known any more: walk on as before.
            self.riding = None;
        }
        if let Some(Riding::Mount { id, mount, tracked }) = &mut self.riding {
            // The mount ticks with its passenger (tickNonPassenger -> tickPassenger).
            let id = *id;
            // The client's copy after its tick: the server's moves of it (its interpolation)
            // move a mount the rider does not control.
            let (world, level) = (&self.world, &self.player.level);
            let t = match (&mut self.entities, &mut self.vehicles) {
                (Some(t), _) => Some(t),
                (None, Some(v)) => Some(&mut **v),
                _ => None,
            };
            let steers = mount.controlled();
            let now = t.and_then(|t| {
                // The tracker treats the mount the player steers as vanilla does (its relative
                // moves are only the packet base).
                t.set_steered(steers.then_some(id));
                let was = t
                    .get(id)
                    .is_some_and(|e| super::entity::interpolation_target(e).is_some());
                let pos = t.tick_early(id, |e, bb| block_free(world, level, e, bb))?;
                let e = t.get(id)?;
                let target = super::entity::interpolation_target(e);
                Some((pos, e.yaw(), e.pitch(), was, target))
            });
            if let Some((pos, yaw, pitch, was, target)) = now
                && (!steers || was)
            {
                // Moved by the server, or steered while an interpolation runs (vanilla's step
                // comes before the rider's travel): where the tracker's interpolation has it.
                mount.follow_tracker(pos, yaw, pitch, was, target.is_some());
                if steers && let Some((p, [y, x])) = target {
                    mount.set_interpolation_target((p, y, x));
                }
            }
            *tracked = now.map(|n| n.0);
            if self.entities.is_some() {
                collect_colliders(
                    self.entities.as_ref(),
                    None,
                    &self.player,
                    Some(id),
                    &mut self.around.boxes,
                    &mut Vec::new(),
                    &self.own.mounts,
                );
            } else {
                self.around.boxes.clear();
            }
            let p = &mut self.player;
            let view = self
                .world
                .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
            let around = modern::Surroundings::new().with_entities(&self.around.boxes);
            mount.set_game_time(level_time(self.piston_clock, p.age));
            // A living mount collides with what the player collides with (canBeCollidedWith).
            modern::tick_mount::<Rules, _>(
                mount,
                p,
                &mut self.ext,
                &around,
                &self.around.boxes,
                &input,
                &view,
                &mut self.packets,
            );
            if steers {
                // The client moved it: the tracker's copy follows (a later interpolation starts
                // from where the client has it).
                let t = match (&mut self.entities, &mut self.vehicles) {
                    (Some(t), _) => Some(t),
                    (None, Some(v)) => Some(&mut **v),
                    _ => None,
                };
                if let Some(t) = t {
                    t.client_moved(
                        id,
                        mount.pos(),
                        mount.yaw(),
                        mount.pitch(),
                        mount.on_ground(),
                    );
                }
            }
            if self.rec.is_some() {
                self.record_riding_tick(&input);
            }
            push_packets(&self.packets, entity_id, out);
            sync_pose_26(pose, &self.player);
            return;
        }
        if let Some(Riding::Boat { id, boat, busy }) = &mut self.riding {
            // The boat ticks with its passenger (tickNonPassenger -> tickPassenger).
            let id = *id;
            let steers = boat.controlled();
            {
                let (world, level) = (&self.world, &self.player.level);
                let t = match (&mut self.entities, &mut self.vehicles) {
                    (Some(t), _) => Some(t),
                    (None, Some(v)) => Some(&mut **v),
                    _ => None,
                };
                if let Some(t) = t {
                    // The tracker knows the boat the player paddles from its passengers too.
                    t.set_steered(steers.then_some(id));
                    let was = t
                        .get(id)
                        .is_some_and(|e| super::entity::interpolation_target(e).is_some());
                    if (!steers || was)
                        && let Some(pos) = t.tick_early(id, |e, bb| block_free(world, level, e, bb))
                        && let Some(e) = t.get(id)
                    {
                        // Someone else steers it, or an interpolation runs: where the tracker's
                        // interpolation has it.
                        boat.follow_tracker(pos, e.yaw(), e.pitch());
                        if steers && let Some((p, [y, x])) = super::entity::interpolation_target(e)
                        {
                            boat.set_interpolation_target((p, y, x));
                        }
                    }
                }
            }
            let mut boat_boxes = Vec::new();
            if self.entities.is_some() {
                collect_colliders(
                    self.entities.as_ref(),
                    None,
                    &self.player,
                    Some(id),
                    &mut self.around.boxes,
                    &mut boat_boxes,
                    &self.own.mounts,
                );
            } else {
                self.around.boxes.clear();
            }
            let p = &mut self.player;
            let view = self
                .world
                .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
            let around = modern::Surroundings::new().with_entities(&self.around.boxes);
            modern::tick_boat::<Rules, _>(
                boat,
                p,
                &mut self.ext,
                &around,
                &boat_boxes,
                &input,
                &view,
                &mut self.packets,
            );
            let k = &input.keys;
            *busy = steers && (k.left || k.right || k.forward || k.back);
            if steers {
                // The client moved it: the tracker's copy follows.
                let t = match (&mut self.entities, &mut self.vehicles) {
                    (Some(t), _) => Some(t),
                    (None, Some(v)) => Some(&mut **v),
                    _ => None,
                };
                if let Some(t) = t {
                    t.client_moved(id, boat.pos(), boat.yaw(), boat.pitch(), boat.on_ground());
                }
            }
            if self.rec.is_some() {
                self.record_riding_tick(&input);
            }
            push_packets(&self.packets, entity_id, out);
            sync_pose_26(pose, &self.player);
            return;
        }
        if !self.pistons.is_empty() {
            self.step_among_pistons(pose, &input, entity_id, out);
            return;
        }
        // The riptide spin's contacts (with entity tracking, while the spin counter runs).
        let mut spin = false;
        if self.entities.is_some() || self.parked.is_some() {
            collect_colliders(
                self.entities.as_ref(),
                self.parked.as_ref(),
                &self.player,
                None,
                &mut self.around.boxes,
                &mut Vec::new(),
                &self.own.mounts,
            );
            spin = self.ext.auto_spin_ticks > 0 && self.entities.is_some();
            if spin {
                self.spin_contacts();
            }
        } else {
            self.around.boxes.clear();
        }
        self.around.player_ticked = true;
        if spin || !self.around.boxes.is_empty() {
            self.step_among_entities(&input, spin);
        } else {
            let p = &mut self.player;
            let view = self
                .world
                .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
            if self.ext_active {
                modern::tick_ext::<Rules, _>(p, &mut self.ext, &input, &view, &mut self.packets);
                self.ext_active = self.ext_wanted();
            } else {
                // Nothing of the extension state can act (no glide, no glider to start one, no
                // rocket): the plain tick, which is tick_ext with a default state, folded.
                modern::tick::<Rules, _>(p, &input, &view, &mut self.packets);
            }
        }
        if self.force_step != ForceStepPosition::Off {
            force_modern_position(&mut self.packets, &mut self.player, self.force_step);
        }
        if self.rec.is_some() {
            let note = (!self.around.boxes.is_empty())
                .then_some("entity collisions and pushes not representable");
            self.record_tick(&input, note);
        }
        push_packets(&self.packets, entity_id, out);
        sync_pose_26(pose, &self.player);
    }
}

impl ModernSim {
    /// `movement_attributes` after `ext`'s attributes changed (the extended tick runs while
    /// one is not at its default).
    fn refresh_movement_attributes(&mut self) {
        let d = modern::MovementAttributes::default();
        let x = &self.ext.attributes;
        self.movement_attributes = x.friction_modifier.value() != d.friction_modifier.value()
            || x.air_drag_modifier.value() != d.air_drag_modifier.value()
            || x.bounciness.value() != d.bounciness.value();
        self.ext_active |= self.movement_attributes;
    }

    /// [`Sim::step`]'s movement with entities to collide with (`self.around.boxes`) or, with
    /// `spin`, the riptide spin's contacts (`self.around.others`): the extended tick with them
    /// (tick_in). Out of line: the plain tick's step stays small.
    #[cold]
    #[inline(never)]
    fn step_among_entities(&mut self, input: &ghast_physics::TickInput, spin: bool) {
        let p = &mut self.player;
        let view = self
            .world
            .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        let others: &[modern::OtherEntity] = if spin { &self.around.others } else { &[] };
        let around = modern::Surroundings::new()
            .with_entities(&self.around.boxes)
            .with_others(others);
        if <Rules as modern::Rules>::SEND_AFTER_ENTITIES
            && super::entities::shulker_opens_near(self.entities.as_ref(), p)
        {
            // 26.3: a shulker opening into the player after its tick moves it before the
            // packets go (`send_after_shulkers`).
            modern::tick_in_deferred::<Rules, _>(
                p,
                &mut self.ext,
                &around,
                input,
                &view,
                &mut self.packets,
            );
            self.shulker_step = true;
        } else {
            modern::tick_in::<Rules, _>(p, &mut self.ext, &around, input, &view, &mut self.packets);
        }
        self.ext_active = self.ext_wanted();
    }

    /// The crosshair along an active item's `attack_range` (see
    /// `ghast_physics::pick::v26_1::attack_range_target`): from the current eye along the
    /// pitch and the head yaw (the yaw of the last step), stretched by the velocity along it.
    /// `None`: the normal pick decides.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn attack_range_target(
        &self,
        q: &PickQuery<'_>,
        eye: [f64; 3],
        held_block: Option<super::data::Block>,
        block_range: f64,
        min: f32,
        max: f32,
        margin: f32,
    ) -> Option<ghast_physics::pick::Target> {
        use super::pick;
        let p = &self.player;
        let eye_now = [p.pos[0], p.pos[1] + f64::from(p.dims.eye_height), p.pos[2]];
        let head_look = pick::view_vector(p.yaw, q.rotation.1);
        pick::attack_range_target(
            &self.world,
            eye_now,
            eye,
            head_look,
            p.vel,
            pick::AttackReach { min, max, margin },
            block_range,
            held_block,
            q.entities,
        )
    }

    /// `ClientLevel.tickEntities` of the trackers: the entities' interpolation step and the
    /// vehicles; whether entities are tracked. A moved interpolation target must be free of
    /// blocks and the border (`Level.noCollision` without the entity part).
    #[inline(always)]
    fn tick_trackers(&mut self) -> bool {
        let (world, level) = (&self.world, &self.player.level);
        let tracking = if let Some(t) = &mut self.entities {
            t.tick_in(
                |e, bb| block_free(world, level, e, bb),
                |p| sleep_height(world, p),
            );
            true
        } else {
            false
        };
        if let Some(v) = &mut self.vehicles {
            v.tick_with(|e, bb| block_free(world, level, e, bb));
        }
        tracking
    }

    /// [`ModernSim::tick_trackers`] with the non-living entities' physics
    /// ([`crate::Interests::ENTITY_PHYSICS`]): each such entity's own tick runs after its
    /// `commonTick` step in the trackers.
    #[inline(never)]
    fn tick_trackers_nonliving(&mut self) -> bool {
        self.nonliving_before_tick();
        let tracking = self.tick_trackers();
        self.tick_nonliving();
        tracking
    }
}
