//! 1.16.5: the other entities of the client world around the player (tracked ticks, pushes,
//! the player's own entity data) and the test hooks into them.

use super::*;

impl Sim16 {
    /// Test hook: the extension state (the dimension type).
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_ext(&self) -> ghast_physics::v1_16_5::PlayerExt {
        self.ext
    }

    /// Test hook: our flags and rockets are read from now on (as after a jump press in the air
    /// with an elytra on).
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_watch_glide(&mut self) {
        self.glide.watch = true;
    }

    /// A tracker for this sim: with the vanilla client's own entity view (tick order,
    /// interpolated positions and boxes) that pushes and entity collisions read.
    pub(super) fn tracker(c: ghast_entity::Config) -> ghast_entity::v1_16_5::Tracker {
        let mut t = ghast_entity::v1_16_5::Tracker::new(c);
        t.track_client_motion(true);
        t
    }

    /// Test hook: the player state (from an oracle record).
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_set_player(&mut self, p: ghast_physics::v1_16_5::PlayerState) {
        self.player = p;
        self.piston_uncertain_at = None;
        self.filed_pos = p.pos;
        // The oracle files its player in its section during the setup (`checkEntityChunkPos`).
        if let Some(t) = &mut self.entities {
            t.self_filed(p.pos);
        }
    }

    /// Test hook: the player's scoreboard name (team rules).
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_set_profile_name(&mut self, name: &str) {
        self.profile_name = name.into();
    }

    /// Test hook: record the session into `path` (written when the sim is dropped). Gated like
    /// the engine replay modules that use it.
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_record(&mut self, path: &std::path::Path) {
        self.rec = Some(crate::record::Recorder::create(path).expect("recording file"));
    }

    /// Test hook: a `login` (own entity id, the overworld) into the entity tracker only.
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_tracker_login(&mut self, own_id: i32) {
        use ghast_protocol::v1_16_5::play::clientbound::id;
        let Some(t) = &mut self.entities else { return };
        let mut b = Vec::new();
        b.extend_from_slice(&own_id.to_be_bytes());
        b.extend_from_slice(&[0, 0, 0xFF, 1]);
        let name = b"minecraft:overworld";
        b.push(name.len() as u8);
        b.extend_from_slice(name);
        b.extend_from_slice(&[10, 0, 0, 0, 10, 0, 0, 0]);
        b.push(name.len() as u8);
        b.extend_from_slice(name);
        b.extend_from_slice(&0i64.to_be_bytes());
        b.extend_from_slice(&[20, 10, 0, 1, 0, 0]);
        let raw = RawPacket {
            id: id::LOGIN,
            body: bytes::Bytes::from(b),
        };
        t.apply(&raw).unwrap();
    }

    /// Test hook: the client position and box the tracker keeps for entity `id`.
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_tracker_type_name(&self, id: i32) -> Option<&'static str> {
        let e = self.entities.as_ref()?.get(id)?;
        Some(ghast_entity::v1_16_5::info(e.entity_type())?.name)
    }

    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_client_box(&self, id: i32) -> Option<([f64; 3], [f64; 6])> {
        let t = self.entities.as_ref()?;
        let (p, b) = view(t, self.parked, id);
        Some((p?, b?))
    }

    /// Test hook: the player state.
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_player(&self) -> &ghast_physics::v1_16_5::PlayerState {
        &self.player
    }

    /// Test hook: the client world's tick order the tracker keeps.
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_tick_order(&self) -> Vec<i32> {
        self.entities
            .as_ref()
            .map(|t| t.client_tick_order().collect())
            .unwrap_or_default()
    }

    /// [`Sim::tick_entities`] with a tracker (`ClientWorld.tickEntities`): the entities after
    /// the player push it after its tick.
    #[inline(never)]
    pub(super) fn tick_tracked(&mut self, pose: &mut Pose) {
        if !std::mem::take(&mut self.around.ticked) {
            // The player did not tick: the other entities still do.
            let w = &self.world;
            if let Some(t) = &mut self.entities {
                t.tick_client(|x, z| w.is_column_loaded(x, z));
                if !self.mounts.seen.is_empty() {
                    let vehicle = self.ride.as_ref().map(|r| r.id());
                    tick_watched_mounts(&mut self.mounts, t, w, self.ext.ultrawarm, vehicle);
                }
            }
            return;
        }
        if self.around.after.is_empty() && self.around.opens.is_empty() {
            return;
        }
        let p = &mut self.player;
        let opens = Opens {
            list: &self.around.opens,
            before: false,
            boxes: &self.around.boxes,
        };
        let mut k = 0;
        for (rank, pusher) in &self.around.after {
            if !opens.list.is_empty() {
                k = opens.run(k, Some(*rank), p, &mut self.ext, &self.world, &self.pistons);
            }
            let push = ghast_physics::v1_16_5::push_by_with(p, self.filed_pos, &self.world, pusher);
            if let Some(v) = push
                && !self.mounts.seen.is_empty()
                && let Some(t) = self.entities.as_ref()
            {
                watched_mount_pushed(&mut self.mounts, t, *rank, v);
            }
        }
        if !opens.list.is_empty() {
            opens.run(k, None, p, &mut self.ext, &self.world, &self.pistons);
        }
        self.around.after.clear();
        self.around.opens.clear();
        if !self.around.empty_boats_after.is_empty() {
            let a = &mut self.around;
            for pusher in std::mem::take(&mut a.empty_boats_after) {
                empty_boat(a, &pusher, true, p, self.filed_pos, &self.world);
            }
        }
        pose.motion = Vec3::new(p.vel[0], p.vel[1], p.vel[2]);
        if let Some(r) = &mut self.rec {
            r.amend_state(&crate::record::state_1_16(&self.player));
        }
    }

    /// The entities around the player for this tick, as the 1.16.5 client's entity tick
    /// (`ClientWorld.tickEntities`) has them around the player's own tick: every tracked entity
    /// takes its interpolation step; the ones that tick before the player push it now, the
    /// boxes it collides with are those of the moment it ticks (after their tick for the
    /// entities before it, before it for the others), and the pushes of the entities after it
    /// are kept for [`Sim::tick_entities`].
    pub(super) fn entities_around(&mut self) {
        let parked = self.parked;
        let left = self.mounts.left;
        let vehicle = self.ride.as_ref().map(|r| r.id());
        let a = &mut self.around;
        a.boxes.clear();
        a.after.clear();
        a.before.clear();
        a.riders.clear();
        if !a.boat_pushes.is_empty() || !a.empty_boats_after.is_empty() || !a.opens.is_empty() {
            a.boat_pushes.clear();
            a.empty_boats_after.clear();
            a.opens.clear();
        }
        let Some(t) = self.entities.as_mut() else {
            return;
        };
        let w = &self.world;
        let loaded = |x: i32, z: i32| w.is_column_loaded(x, z);
        let p = &self.player;
        // Farther than any move of one tick can reach (the physics filters exactly).
        let reach = |v: f64| v.abs() + 3.0;
        let mut m = [reach(p.vel[0]), reach(p.vel[1]), reach(p.vel[2])];
        // In a boat: around the boat (the server may have moved it away from the seat), as far
        // as it can move.
        let mut at = p.bb;
        let vehicle_box = match self.ride.as_deref() {
            Some(Ride16::Boat(r)) => Some((r.boat.bb, r.boat.vel)),
            Some(Ride16::Cart(c)) => Some((c.cart.bb, [0.0; 3])),
            Some(Ride16::Mount(m)) => Some((m.mount.bb, m.mount.vel)),
            None => None,
        };
        if let Some((b, v)) = vehicle_box {
            let b = &b;
            at = ghast_physics::math::Aabb {
                min_x: at.min_x.min(b.min_x),
                min_y: at.min_y.min(b.min_y),
                min_z: at.min_z.min(b.min_z),
                max_x: at.max_x.max(b.max_x),
                max_y: at.max_y.max(b.max_y),
                max_z: at.max_z.max(b.max_z),
            };
            for i in 0..3 {
                m[i] = m[i].max(reach(v[i]));
            }
        }
        // The colliders that tick after the player: their boxes before their tick.
        let mut any = false;
        let mut shulker_seen = false;
        for e in t.iter() {
            let bits = entity_bits(e);
            if bits == 0 {
                continue;
            }
            any = true;
            if bits & COLLIDES != 0 && !shulker_seen {
                shulker_seen = t.client_shulker_opening(e.id()).is_some();
            }
            if bits & (PUSH_LIVING | PUSH_BOAT) != 0
                && e.vehicle().is_some()
                && let (Some(q), Some(b)) = view(t, parked, e.id())
            {
                a.riders.push((e.id(), e.vehicle().unwrap_or(0), q, b));
            }
            if bits & COLLIDES == 0 || vehicle == Some(e.id()) {
                continue;
            }
            if let Some((q, b)) = pose_of(t, parked, e.id())
                && near(&b, &at, m)
                && !t.ticks_before_self(e.id())
                && t.client_alive(e.id())
                && loaded((q[0].floor() as i32) >> 4, (q[2].floor() as i32) >> 4)
            {
                a.boxes.push(aabb(b));
            }
        }
        t.self_filed(self.filed_pos);
        // A shulker pushes from where its tick began (its tick pushes before it sits back on
        // its block with the box of its new opening): a piston may have moved it, its shell
        // may open.
        let mut shulkers: Vec<(i32, [f64; 3], [f64; 6])> = Vec::new();
        if std::mem::take(&mut self.piston_moved_shulker) || shulker_seen {
            for e in t.iter() {
                if type_name(e) == Some("shulker")
                    && let (Some(p), Some(b)) = view(t, parked, e.id())
                {
                    shulkers.push((e.id(), p, b));
                }
            }
        }
        t.tick_client(loaded);
        a.ticked = true;
        if !self.mounts.seen.is_empty() {
            tick_watched_mounts(&mut self.mounts, t, w, self.ext.ultrawarm, vehicle);
        }
        if !any {
            return;
        }
        // The local player rides: in a boat we control, the other entities still collide and
        // push (the passenger's velocity is kept, its own boat excluded); on other vehicles
        // (not simulated) neither.
        // (The boat we got off by sneaking still lists us until the server says otherwise.)
        if let Some(me) = t.self_id()
            && t.iter().any(|e| {
                e.passengers().contains(&me)
                    && parked.is_none_or(|k| k.id != e.id())
                    && left != Some(e.id())
            })
        {
            let Some(id) = vehicle else {
                a.boxes.clear();
                return;
            };
            // Our boat's box is not in the list (its client view is the tracker's).
            let skip = t.client_box(id).map(aabb);
            a.boxes.retain(|b| Some(*b) != skip);
        }
        let own: &str = &self.profile_name;
        let teams = self.teams.as_deref().filter(|t| t.any_rule());
        for e in t.iter() {
            let bits = entity_bits(e);
            if bits == 0 {
                continue;
            }
            let id = e.id();
            if vehicle == Some(id) {
                continue;
            }
            let Some((pos, b)) = pose_of(t, parked, id) else {
                continue;
            };
            // Every test below asks for a box near `at` (which holds the player's box) within
            // `m` (at least 3) or less; only a shulker may push with another box.
            if !near(&b, &at, m) && !shulkers.iter().any(|s| s.0 == id) {
                debug_assert!(!near(&b, &p.bb, [0.25; 3]));
                continue;
            }
            let before = t.ticks_before_self(id);
            if bits & COLLIDES != 0
                && before
                && near(&b, &at, m)
                && t.client_alive(id)
                && loaded((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4)
            {
                a.boxes.push(aabb(b));
            }
            // An opening shulker shell moves what is in its new box (`ShulkerEntity.tick`).
            if self.entity_push
                && bits & COLLIDES != 0
                && let Some((face, open, prev)) = t.client_shulker_opening(id)
                && open > prev
                && near(
                    &b,
                    if before { &p.bb } else { &at },
                    if before { [0.25; 3] } else { m },
                )
                && t.client_ticks(e, loaded)
            {
                let rank = t.client_tick_rank(id).unwrap_or(u32::MAX).saturating_mul(4);
                a.opens.push((rank, before, aabb(b), face, open, prev));
            }
            if !self.entity_push || bits & (PUSH_LIVING | PUSH_BOAT) == 0 {
                continue;
            }
            let (pos, b) = match shulkers.iter().find(|s| s.0 == id) {
                Some(s) if before => (s.1, s.2),
                _ => (pos, b),
            };
            // Boats reach 0.2 farther; nothing else can touch the player (the ones after it
            // push the moved player: anything its move can reach).
            let (margin, from) = if before { ([0.25; 3], &p.bb) } else { (m, &at) };
            if !near(&b, from, margin) || !t.client_ticks(e, loaded) {
                continue;
            }
            // A spectator player has noClip and pushes nothing.
            if t.is_spectator(e) {
                continue;
            }
            // canBePushedBy: the pusher's and the player's team collision rules.
            if let Some(teams) = teams {
                let mut buf = [0u8; 36];
                let name = match t.scoreboard_name(e) {
                    Some(n) => n,
                    None => e.uuid().hyphenated().encode_lower(&mut buf),
                };
                if !teams.may_push(name, own) {
                    continue;
                }
            }
            let kind = if bits & PUSH_BOAT != 0 {
                ghast_physics::v1_16_5::PushKind::Boat
            } else {
                ghast_physics::v1_16_5::PushKind::Living
            };
            // Room after each rank for its passengers (they tick right after it).
            let rank = t.client_tick_rank(id).unwrap_or(u32::MAX).saturating_mul(4);
            let pusher = ghast_physics::v1_16_5::Pusher::new(pos, aabb(b), kind);
            if bits & PUSH_BOAT != 0 && e.passengers().is_empty() {
                empty_boat(a, &pusher, before, p, self.filed_pos, &self.world);
            }
            if before {
                a.before.push((rank, pusher));
            } else {
                a.after.push((rank, pusher));
            }
        }
        if !a.riders.is_empty() {
            rider_pushes(t, a, &p.bb, &at, m, self.entity_push, teams, own, &loaded);
        }
        a.before.sort_by_key(|x| x.0);
        a.after.sort_by_key(|x| x.0);
        if !a.opens.is_empty() {
            a.opens.sort_by_key(|x| x.0);
        }
        let p = &mut self.player;
        let mut k = 0;
        for (rank, pusher) in &a.before {
            if !a.opens.is_empty() {
                let o = Opens {
                    list: &a.opens,
                    before: true,
                    boxes: &a.boxes,
                };
                k = o.run(k, Some(*rank), p, &mut self.ext, &self.world, &self.pistons);
            }
            let push = ghast_physics::v1_16_5::push_by_with(p, self.filed_pos, &self.world, pusher);
            if let Some(v) = push
                && !self.mounts.seen.is_empty()
            {
                watched_mount_pushed(&mut self.mounts, t, *rank, v);
            }
        }
        if !a.opens.is_empty() {
            let o = Opens {
                list: &a.opens,
                before: true,
                boxes: &a.boxes,
            };
            o.run(k, None, p, &mut self.ext, &self.world, &self.pistons);
        }
    }

    /// `entity_metadata` for our own entity (read once a riptide trident was held): the living
    /// entity flags (index 7), whose bit 4 is the riptide spin.
    pub(super) fn own_metadata(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::defs::p754::types::EntityMetadataValue as V;
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let mut r = ghast_protocol::Reader::new(&raw.body);
        let id = r.read_varint()?;
        if id != self.rt.own_id {
            if self.glide.pending.iter().any(|r| r.0 == id) {
                self.rocket_metadata(raw, id)?;
            }
            return Ok(());
        }
        let p: cb::EntityMetadata = raw.decode_as()?;
        for e in &p.metadata {
            match (e.key, &e.value) {
                (7, V::Byte(b)) => {
                    self.ext.apply_living_flags(*b as u8);
                    self.living_flags = Some(*b as u8);
                }
                // Entity.POSE as the server sends it with a sleep or wake-up: setPose's
                // calculateDimensions at once (the 0.2 × 0.2 box, or the standing box grown
                // from its minimum corner). Other poses: the client's own updatePose decides.
                (6, V::Pose(pose))
                    if *pose == 2 || self.player.pose == ghast_physics::v1_16_5::Pose::Sleeping =>
                {
                    use ghast_physics::v1_16_5::Pose;
                    self.player.set_pose(match pose {
                        1 | 4 => Pose::FallFlying,
                        2 => Pose::Sleeping,
                        3 => Pose::Swimming,
                        5 => Pose::Crouching,
                        _ => Pose::Standing,
                    });
                }
                // LivingEntity.SLEEPING_POSITION: onTrackedDataSet → setPositionInBed
                (13, V::OptPosition(p)) => {
                    if let Some(b) = p {
                        self.player.set_position(
                            f64::from(b.x) + 0.5,
                            f64::from(b.y) + 0.6875,
                            f64::from(b.z) + 0.5,
                        );
                    }
                    // isSleeping: the pose follows in the tick (updatePose)
                    self.ext.sleeping = p.is_some();
                    self.update_slow();
                    self.sleep = Some(*p);
                    self.set_bed(*p);
                    self.respawned_asleep = false;
                }
                // PlayerEntity.ABSORPTION_AMOUNT (its first entry: 14).
                (14, V::Float(a)) => {
                    self.absorption = *a;
                    self.absorption_dirty = true;
                }
                // Entity.AIR (index 1).
                (1, V::VarInt(a)) => self.air = Some(*a),
                // The shared flags (sprinting, swimming, fall flying; sneaking is the input's:
                // `ClientPlayerEntity.isSneaking`).
                (0, V::Byte(b)) => {
                    self.server_flags = Some(*b as u8);
                    self.ext.apply_shared_flags(&mut self.player, *b as u8);
                    if let Some(r) = &mut self.rec {
                        r.note("own entity flags not representable");
                    }
                }
                _ => {}
            }
        }
        self.update_slow();
        Ok(())
    }
}

/// [`view`] when both parts are known, in one lookup for all but the parked vehicle.
#[inline]
fn pose_of(
    t: &ghast_entity::v1_16_5::Tracker,
    parked: Option<Parked16>,
    id: i32,
) -> Option<([f64; 3], [f64; 6])> {
    if parked.is_some_and(|k| k.id == id) {
        let (p, b) = view(t, parked, id);
        return Some((p?, b?));
    }
    t.client_pose(id)
}

/// The opening shulkers of one side of the player's tick ([`Around16::opens`]).
struct Opens<'a> {
    list: &'a [ShulkerOpen],
    before: bool,
    boxes: &'a [ghast_physics::math::Aabb],
}

impl Opens<'_> {
    /// Moves the player by the opening shulkers from index `k` on whose tick rank is below
    /// `upto` (`None`: all); returns the next index.
    #[cold]
    #[inline(never)]
    fn run<W: ghast_physics::BlockView<State = ghast_physics::v1_16_5::BlockState>>(
        &self,
        mut k: usize,
        upto: Option<u32>,
        p: &mut ghast_physics::v1_16_5::PlayerState,
        ext: &mut ghast_physics::v1_16_5::PlayerExt,
        world: &W,
        pistons: &ghast_physics::v1_16_5::Pistons,
    ) -> usize {
        while k < self.list.len() && upto.is_none_or(|r| self.list[k].0 < r) {
            let o = &self.list[k];
            k += 1;
            if o.1 != self.before {
                continue;
            }
            let around = ghast_physics::v1_16_5::Surroundings::new().with_entities(self.boxes);
            ghast_physics::v1_16_5::push_by_opening_shulker(
                p, ext, &around, world, pistons, &o.2, o.3, o.4, o.5,
            );
        }
        k
    }
}
