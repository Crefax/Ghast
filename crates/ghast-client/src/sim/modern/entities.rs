//! Modern versions: our own entity's data and the other entities around the player (the ones
//! that tick before it, their pushes after its tick).

use super::*;

impl ModernSim {
    /// `set_entity_data`, `add_entity`, `remove_entities` for our own entity and attached
    /// rockets (everything else is read only up to the entity id, or the entity type).
    pub(super) fn own_entity_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use super::proto::play::clientbound as cb;
        use super::proto::types::EntityMetadataEntryValue as V;
        let mut r = ghast_protocol::Reader::new(&raw.body);
        match raw.id {
            cb::id::ENTITY_METADATA => {
                let id = r.read_varint()?;
                let rocket = self.own.rockets.iter().position(|&(rid, _)| rid == id);
                let mount = self.own.mounts.iter().position(|m| m.id == id);
                if id != self.own.id && rocket.is_none() && mount.is_none() {
                    return Ok(());
                }
                let p: cb::EntityMetadata = raw.decode_as()?;
                for e in &p.metadata {
                    match (&e.value, e.key) {
                        (V::Byte(b), DATA_SHARED_FLAGS) if id == self.own.id => {
                            self.server_flags = Some(*b as u8);
                            self.ext.apply_shared_flags(&mut self.player, *b as u8);
                            self.ext_active |= self.ext.fall_flying;
                        }
                        // Entity.DATA_AIR_SUPPLY_ID.
                        (V::Int(a), 1) if id == self.own.id => self.air = Some(*a),
                        // Entity.DATA_TICKS_FROZEN.
                        (V::Int(a), 7) if id == self.own.id => self.frozen = *a,
                        // Player.DATA_PLAYER_ABSORPTION_ID (after Avatar's two entries).
                        (V::Float(a), 17) if id == self.own.id => {
                            self.absorption = *a;
                            self.absorption_dirty = true;
                        }
                        // LivingEntity.SLEEPING_POS_ID: onSyncedDataUpdated → setPosToBed (the
                        // bed's sleep height + 0.125; nothing moves without a bed there)
                        (V::OptionalBlockPos(p), DATA_SLEEPING_POS) if id == self.own.id => {
                            // (26.1 / 26.2: the block's centre + 0.6875, bed or not)
                            if let Some(b) = p
                                && let Some(dy) = if SLEEP_ON_BED_ONLY {
                                    sleep_height(&self.world, [b.x, b.y, b.z]).map(|h| h + 0.125)
                                } else {
                                    Some(0.6875)
                                }
                            {
                                self.player.set_pos(
                                    f64::from(b.x) + 0.5,
                                    f64::from(b.y) + dy,
                                    f64::from(b.z) + 0.5,
                                );
                            }
                            // isSleeping: the pose follows in the tick (updatePlayerPose)
                            self.ext.sleeping = p.is_some();
                            self.ext_active |= self.ext.sleeping;
                            self.sleep = Some(*p);
                            self.news = true;
                        }
                        // Entity.DATA_POSE as the server sends it with a sleep or wake-up:
                        // setPose's refreshDimensions at once. Other poses: the client's own
                        // updatePlayerPose decides.
                        (V::Pose(pose), DATA_POSE)
                            if id == self.own.id
                                && (*pose == 2 || self.player.pose == modern::Pose::Sleeping) =>
                        {
                            self.player.set_pose(match pose {
                                1 => modern::Pose::FallFlying,
                                2 => modern::Pose::Sleeping,
                                3 => modern::Pose::Swimming,
                                4 => modern::Pose::SpinAttack,
                                5 => modern::Pose::Crouching,
                                7 => modern::Pose::Dying,
                                _ => modern::Pose::Standing,
                            });
                        }
                        (V::Byte(b), DATA_LIVING_FLAGS) if id == self.own.id => {
                            self.ext.apply_living_flags(*b as u8);
                            self.ext_active |= self.ext.spin_attack;
                        }
                        (V::HumanoidArm(a), DATA_PLAYER_MAIN_HAND) if id == self.own.id => {
                            // HumanoidArm: LEFT 0, RIGHT 1.
                            self.own.main_arm_left = a.0 == 0;
                        }
                        (V::Boolean(b), DATA_BABY) if mount.is_some() => {
                            self.own.mounts[mount.unwrap_or(0)].baby = *b;
                        }
                        (V::Int(t), DATA_BOOST_TIME)
                            if mount.is_some_and(|k| {
                                EntityIds::get().steered.contains(&self.own.mounts[k].ty)
                            }) =>
                        {
                            // ItemBasedSteering.onSynced: a boost of `t` ticks starts.
                            self.own.mounts[mount.unwrap_or(0)].boost = Some(*t);
                            if let Some(Riding::Mount { id: rid, mount, .. }) = &mut self.riding
                                && *rid == id
                            {
                                mount.set_boost_time_in::<Rules>(*t);
                            } else if self.parked.is_some_and(|p| p.id == id && p.living)
                                && let Some(m) = &mut self.left_mount
                            {
                                m.set_boost_time_in::<Rules>(*t);
                            }
                        }
                        (V::Pose(_) | V::Long(_) | V::Boolean(_), _)
                            if mount.is_some_and(|k| {
                                EntityIds::get().horses[5..].contains(&self.own.mounts[k].ty)
                            }) && matches!(
                                e.key,
                                DATA_POSE | DATA_CAMEL_LAST_POSE | DATA_CAMEL_DASH
                            ) =>
                        {
                            // A camel's pose, pose change tick and dash flag.
                            let k = mount.unwrap_or(0);
                            let target = match &mut self.riding {
                                Some(Riding::Mount { id: rid, mount, .. }) if *rid == id => {
                                    Some(&mut **mount)
                                }
                                _ if self.parked.is_some_and(|p| p.id == id && p.living) => {
                                    self.left_mount.as_deref_mut()
                                }
                                _ => None,
                            };
                            match e.value {
                                V::Pose(p) => {
                                    self.own.mounts[k].camel_pose.0 = p == 10;
                                    if let Some(m) = target {
                                        m.set_camel_sitting(p == 10);
                                    }
                                }
                                V::Long(t) => {
                                    self.own.mounts[k].camel_pose.1 = t;
                                    if let Some(m) = target {
                                        m.set_last_pose_change_tick(t);
                                    }
                                }
                                V::Boolean(b) => {
                                    if let Some(m) = target {
                                        m.set_dashing(b);
                                    } else {
                                        let g = self.tracked_on_ground(id);
                                        self.own.dash_synced(k, b, self.player.age, g);
                                    }
                                }
                                _ => {}
                            }
                        }
                        (V::Boolean(b), DATA_STAYS_STILL)
                            if mount.is_some_and(|k| {
                                self.own.mounts[k].ty == EntityIds::get().happy_ghast
                            }) =>
                        {
                            // HappyGhast.STAYS_STILL: kept still, the rider does not steer.
                            self.own.mounts[mount.unwrap_or(0)].stays_still = *b;
                            if let Some(Riding::Mount { id: rid, mount, .. }) = &mut self.riding
                                && *rid == id
                            {
                                mount.set_stays_still(*b);
                            } else if self.parked.is_some_and(|p| p.id == id && p.living)
                                && let Some(m) = &mut self.left_mount
                            {
                                m.set_stays_still(*b);
                            }
                        }
                        (V::Boolean(b), DATA_NAUTILUS_DASH)
                            if mount.is_some_and(|k| {
                                EntityIds::get().nautili.contains(&self.own.mounts[k].ty)
                            }) =>
                        {
                            // AbstractNautilus.DASH from the server: its dash cooldown starts.
                            if let Some(Riding::Mount { id: rid, mount, .. }) = &mut self.riding
                                && *rid == id
                            {
                                mount.set_dash(*b);
                            } else if self.parked.is_some_and(|p| p.id == id && p.living)
                                && let Some(m) = &mut self.left_mount
                            {
                                m.set_dash(*b);
                            } else if let Some(k) = mount {
                                let g = self.tracked_on_ground(id);
                                self.own.dash_synced(k, *b, self.player.age, g);
                            }
                        }
                        (V::Byte(f), DATA_MOUNT_FLAGS) if mount.is_some() => {
                            self.own.mounts[mount.unwrap_or(0)].flags = *f as u8;
                            if let Some(Riding::Mount { id: rid, mount, .. }) = &mut self.riding
                                && *rid == id
                            {
                                mount.set_horse_flags(*f as u8);
                            }
                        }
                        (V::OptionalUnsignedInt(v), DATA_ATTACHED_TO_TARGET) => {
                            if let Some(k) = rocket
                                && *v - 1 == self.own.id
                            {
                                let (rid, pos) = self.own.rockets.swap_remove(k);
                                let ok = self.ext.attach_rocket(rid, pos);
                                self.ext_active |= ok;
                                log::debug!("firework rocket {rid} attached to us ({ok})");
                            }
                        }
                        _ => {}
                    }
                }
            }
            cb::id::SPAWN_ENTITY => {
                let id = r.read_varint()?;
                r.skip(16)?; // uuid
                let ty = r.read_varint()?;
                if EntityIds::is_boat(ty) {
                    self.own.boat_spawned(id, self.player.age);
                }
                // Vehicles the player may ride (the full tracker knows them when it runs).
                let ids = EntityIds::get();
                if self.entities.is_none()
                    && u16::try_from(ty)
                        .ok()
                        .and_then(super::data::entity_type)
                        .and_then(|t| vehicle_kind(t.name))
                        .is_some()
                {
                    self.vehicle_tracker_mut().apply(raw)?;
                    if !ids.is_mount(ty) {
                        return Ok(());
                    }
                }
                if ids.is_mount(ty) {
                    self.own.mounts.retain(|m| m.id != id);
                    if self.own.mounts.len() >= MAX_MOUNTS {
                        self.own.mounts.remove(0);
                    }
                    self.own.mounts.push(Mount {
                        id,
                        ty,
                        baby: false,
                        flags: 0,
                        saddled: false,
                        attrs: Vec::new(),
                        boost: None,
                        stays_still: false,
                        camel_pose: (false, 0),
                        spawned: self.player.age,
                        dash: (0, false, self.player.age),
                        grounded: false,
                    });
                    self.filter_dirty |= self.own.mounts.len() == 1;
                    return Ok(());
                }
                if ty != ids.firework_rocket {
                    return Ok(());
                }
                let p: cb::SpawnEntity = raw.decode_as()?;
                if self.own.rockets.len() >= MAX_PENDING_ROCKETS {
                    self.own.rockets.remove(0);
                }
                self.own.rockets.push((id, [p.x, p.y, p.z]));
            }
            cb::id::ENTITY_DESTROY => {
                if self.own.rockets.is_empty()
                    && self.ext.rocket_count() == 0
                    && self.own.mounts.is_empty()
                    && self.vehicles.is_none()
                    && self.riding.is_none()
                {
                    return Ok(());
                }
                let p: cb::EntityDestroy = raw.decode_as()?;
                if let Some(v) = &mut self.vehicles {
                    v.apply(raw)?;
                }
                for id in p.entity_ids {
                    self.own.rockets.retain(|&(rid, _)| rid != id);
                    self.own.mounts.retain(|m| m.id != id);
                    self.ext.remove_rocket(id);
                    // The vehicle is gone: its passenger is off (removePassenger).
                    if self.riding.as_ref().is_some_and(|v| v.id() == id) {
                        self.riding = None;
                    }
                    if self.parked.is_some_and(|p| p.id == id) {
                        self.parked = None;
                    }
                }
                if self.vehicles.as_ref().is_some_and(|v| v.is_empty()) {
                    self.vehicles = None;
                    self.filter_dirty = true;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// `ClientLevel.tickEntities` up to the player: the entities near it that tick before it
    /// (before its root vehicle when riding) tick now, and their pushes act before its tick.
    #[inline(never)]
    pub(super) fn tick_before_player(&mut self, pose: &mut Pose) {
        let Some(t) = &mut self.entities else { return };
        let me = self.riding.as_ref().map_or(self.own.id, Riding::id);
        let Some(me_seq) = t.tick_seq(me) else { return };
        let p = &self.player;
        let reach = |v: f64| v.abs() + 4.0;
        let (rx, ry, rz) = (reach(p.vel[0]), reach(p.vel[1]), reach(p.vel[2]));
        let pre = &mut self.around.pre;
        pre.clear();
        let mut found: Vec<(u64, i32)> = Vec::new();
        for e in t.iter() {
            let [x, y, z] = e.position();
            if (x - p.pos[0]).abs() > rx + 2.0
                || (y - p.pos[1]).abs() > ry + 2.0
                || (z - p.pos[2]).abs() > rz + 2.0
            {
                continue;
            }
            // While the riptide spin counter runs every entity is a possible contact.
            if entity_bits(e) & (COLLIDES | PUSH_LIVING | PUSH_BOAT) == 0
                && self.riding.is_none()
                && self.ext.auto_spin_ticks <= 0
            {
                continue;
            }
            let Some(seq) = t.tick_seq(e.id()).filter(|&q| q < me_seq) else {
                continue;
            };
            found.push((seq, e.id()));
        }
        if found.is_empty() {
            return;
        }
        found.sort_unstable();
        let (world, level) = (&self.world, &self.player.level);
        for &(_, id) in &found {
            t.tick_early(id, |e, bb| block_free(world, level, e, bb));
            pre.push(id);
        }
        if self.riding.is_none() {
            self.push_player(pose, true);
        }
    }

    /// The pushes of the entities that ticked after the player (`LivingEntity.pushEntities`,
    /// `AbstractBoat.tick`), each with its box after its own tick.
    #[inline(never)]
    pub(super) fn push_player(&mut self, pose: &mut Pose, before: bool) {
        if !self.entity_push {
            return;
        }
        let p = &self.player;
        let a = &mut self.around;
        a.pushers.clear();
        a.opens.clear();
        let parked = self.parked.as_ref();
        // The boat the player left pushes from where it is (without the tracker, only it).
        if let Some(k) = parked
            && !before
            && self.entities.as_ref().is_none_or(|t| t.get(k.id).is_none())
        {
            a.pushers.push((
                i64::from(k.id),
                modern::Pusher::new(
                    k.pos,
                    aabb(k.bb),
                    if k.living {
                        modern::PushKind::Living
                    } else {
                        modern::PushKind::Boat
                    },
                ),
                None,
            ));
        }
        // Boats reach 0.2 farther; nothing else can touch the player.
        let near = Near::new(&p.bb, [0.25; 3]);
        for e in self.entities.iter().flat_map(|t| t.iter()) {
            let t = self.entities.as_ref().unwrap();
            if near.rules_out(parked, e) {
                continue;
            }
            // Those that tick before the player pushed it before its tick.
            if before != (!a.pre.is_empty() && a.pre.contains(&e.id())) {
                continue;
            }
            let bits = entity_bits(e);
            if bits & (PUSH_LIVING | PUSH_BOAT) == 0 {
                continue;
            }
            let Some((pos, b)) = Parked::of(parked, e).or_else(|| entity_box(e)) else {
                continue;
            };
            if near.misses(&b) {
                continue;
            }
            // Only ticking entities push (their column is loaded).
            if !t.is_ticking(e) {
                continue;
            }
            // Entity.push: a spectator player has noPhysics (set in its tick) and pushes
            // nothing. A dead or dying pusher still pushes (its aiStep runs until removed).
            if t.is_spectator(e) {
                continue;
            }
            // A shulker (the one living type the player collides with) whose shell opened in its
            // tick moves the player at the end of that tick (`Shulker.onPeekAmountChange`).
            if bits & COLLIDES != 0
                && let Some((face, open, before)) = super::entity::shulker_opening(e)
                && open > before
            {
                let seq = t.tick_seq(e.id()).map_or(i64::MAX, |q| q as i64);
                let o =
                    modern::ShulkerOpening::new(pos, super::entity::scale(e), face, before, open);
                a.opens.push((seq, o));
            }
            // EntitySelector.pushableBy: the pusher's and the player's team collision rules.
            if let Some(teams) = self.teams.as_deref().filter(|t| t.any_rule()) {
                let mut buf = [0u8; 36];
                if !teams.may_push(scoreboard_name(t, e, &mut buf), &self.profile_name) {
                    continue;
                }
            }
            let kind = if bits & PUSH_BOAT != 0 {
                modern::PushKind::Boat
            } else {
                modern::PushKind::Living
            };
            // In the client's tick order.
            let seq = t.tick_seq(e.id()).map_or(i64::MAX, |q| q as i64);
            // A mount or boat the client keeps a motion for, carrying nobody (`!isVehicle`):
            // the same `Entity.push` pushes it too.
            let half =
                (e.passengers().is_empty() && t.client_motion(e.id()).is_some()).then_some(e.id());
            // A shulker pushes with its box from before its tick (its shell grows after).
            let b = if bits & COLLIDES != 0 {
                super::entity::shulker_box_before_tick(e).unwrap_or(b)
            } else {
                b
            };
            a.pushers
                .push((seq, modern::Pusher::new(pos, aabb(b), kind), half));
        }
        if a.pushers.is_empty() && a.opens.is_empty() {
            return;
        }
        a.pushers.sort_by_key(|x| x.0);
        if !a.opens.is_empty() {
            a.opens.sort_by_key(|x| x.0);
        }
        let p = &mut self.player;
        let view = self
            .world
            .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        let mut halves: Vec<(i32, [f64; 2])> = Vec::new();
        let mut k = 0;
        for (seq, pusher, half) in &a.pushers {
            if !a.opens.is_empty() {
                k = run_opens(&a.opens, k, Some(*seq), p, &mut self.ext, &a.boxes, &view);
            }
            if let Some(d) = modern::push_by_pair::<Rules, _>(p, &self.ext, &view, pusher)
                && let Some(id) = half
            {
                halves.push((*id, d));
            }
        }
        if !a.opens.is_empty() {
            run_opens(&a.opens, k, None, p, &mut self.ext, &a.boxes, &view);
            a.opens.clear();
        }
        if let Some(t) = &mut self.entities {
            for (id, d) in halves {
                t.push_motion(id, d);
            }
        }
        pose.motion = Vec3::new(p.vel[0], p.vel[1], p.vel[2]);
    }
}

impl ModernSim {
    /// 26.3 `Minecraft.tick`: `LocalPlayer.sendChanges` after the entities, for a player tick
    /// that left its packets because a shulker near it opened.
    #[cold]
    #[inline(never)]
    pub(super) fn send_after_shulkers(&mut self, pose: &mut Pose) {
        self.shulker_step = false;
        self.packets.clear();
        modern::send_after_entities::<Rules>(&mut self.player, &mut self.packets);
        if self.force_step != ForceStepPosition::Off {
            force_modern_position(&mut self.packets, &mut self.player, self.force_step);
        }
        self.send_due = true;
        sync_pose_26(pose, &self.player);
    }
}

/// A tracked shulker near the player (`p`) whose shell opens in its next tick: it may move the
/// player after the player's tick (26.3 then sends the packets after the entities).
#[cold]
#[inline(never)]
pub(super) fn shulker_opens_near(
    t: Option<&super::entity::Tracker>,
    p: &modern::PlayerState,
) -> bool {
    let Some(t) = t else {
        return false;
    };
    t.iter().any(|e| {
        entity_bits(e) & (COLLIDES | PUSH_LIVING) == COLLIDES | PUSH_LIVING
            && super::entity::shulker_opens(e)
            && entity_box(e).is_some_and(|(_, b)| {
                // A shell grows at most 3 blocks (scale 3) in a tick's worth of opening.
                let m = 3.5;
                !(b[3] < p.bb.min_x - m
                    || b[0] > p.bb.max_x + m
                    || b[4] < p.bb.min_y - m
                    || b[1] > p.bb.max_y + m
                    || b[5] < p.bb.min_z - m
                    || b[2] > p.bb.max_z + m)
            })
    })
}

/// Moves the player by the opening shulkers of `opens` from index `k` on whose tick order is
/// below `upto` (`None`: all); returns the next index. `boxes`: the collidable entity boxes.
#[cold]
#[inline(never)]
fn run_opens<W: ghast_physics::BlockView<State = BlockState>>(
    opens: &[(i64, modern::ShulkerOpening)],
    mut k: usize,
    upto: Option<i64>,
    p: &mut modern::PlayerState,
    ext: &mut modern::PlayerExt,
    boxes: &[ghast_physics::math::Aabb],
    world: &W,
) -> usize {
    while k < opens.len() && upto.is_none_or(|s| opens[k].0 < s) {
        let around = modern::Surroundings::new().with_entities(boxes);
        modern::push_by_opening_shulker::<Rules, _>(p, ext, &around, world, &opens[k].1);
        k += 1;
    }
    k
}
