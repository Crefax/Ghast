//! The modern [`Tracker`]: construction, tick order and chunk membership, the tick entry points
//! and the packet dispatch (`apply*`).

use super::*;

impl Tracker {
    /// An empty tracker.
    #[must_use]
    pub fn new(config: Config) -> Self {
        let mut wanted = IdMask::default();
        wanted.add(CORE_IDS);
        // Kept types: their packets come, the others' stop after the entity id.
        if config.equipment || !config.kept_types.is_empty() {
            wanted.add(EQUIPMENT_IDS);
        }
        if config.effects || !config.kept_types.is_empty() {
            wanted.add(EFFECT_IDS);
        }
        if config.reads_tab_list() {
            wanted.add(PLAYER_LIST_IDS);
        }
        if config.events {
            wanted.add(EVENT_IDS);
        }
        Tracker {
            store: Entities {
                era: super::ERA,
                ..Entities::new(config)
            },
            dimension: String::new(),
            wanted,
            chunks: Fast::default(),
            ghosts: Fast::default(),
            order: Fast::default(),
            next_seq: 0,
            order_cap: 0,
            early: Vec::new(),
            order_dirty: false,
            game_time: 0,
            frozen: false,
            frozen_steps: 0,
        }
    }

    /// `EntityTickList.add`: an id that is already a member keeps its place.
    pub(super) fn start_ticking(&mut self, id: i32) {
        let next = &mut self.next_seq;
        let mut added = false;
        self.order.entry(id).or_insert_with(|| {
            *next += 1;
            added = true;
            *next
        });
        if added {
            self.added_to_order();
        }
    }

    /// After a new tick list entry: undoes a growth forced by deletion markers, renumbers when
    /// the numbers ran out.
    #[cold]
    #[inline(never)]
    fn added_to_order(&mut self) {
        crate::store::after_insert(&mut self.order, self.order_cap);
        self.order_cap = self.order.capacity();
        if self.next_seq == u32::MAX {
            self.renumber();
        }
    }

    /// Renumbers the tick list from 1, keeping its order (the numbers are stored as `u32`; this
    /// runs once per four billion entries).
    #[cold]
    fn renumber(&mut self) {
        let mut v: Vec<(u32, i32)> = self.order.iter().map(|(&id, &q)| (q, id)).collect();
        v.sort_unstable();
        for (n, (_, id)) in v.iter().enumerate() {
            self.order.insert(*id, n as u32 + 1);
        }
        self.next_seq = v.len() as u32;
    }

    /// The entity's place in the client's tick list (`ClientLevel.tickingEntities`, the order
    /// `tickEntities` runs them in and, within a chunk section, the order `getEntities` lists
    /// them in): a number that grows with each entity that starts ticking; `None` while it does
    /// not tick. Entities start ticking when they spawn into a loaded chunk column, when their
    /// column loads, or when they move into a loaded column; they stop when removed or when their
    /// column unloads, and re-enter at the end; a passenger by its own position, which its
    /// vehicle sets in the tick (a passenger whose interpolation step leaves the loaded columns
    /// and whose seat brings it back re-enters at the end). The local player (its id from the login packet)
    /// enters first at login and at a dimension change, and last at a respawn in the same
    /// dimension. Several entities entering at the same moment for a column load or a move are
    /// ordered by id (vanilla's order there follows its section storage). After 2³² − 1 entries
    /// the numbers restart from 1 with the order kept.
    #[must_use]
    pub fn tick_seq(&self, id: i32) -> Option<u64> {
        self.order
            .get(&id)
            .map(|&q| u64::from(q))
            .filter(|_| self.member(id))
    }

    /// The [`Tracker::tick_seq`] the next entity to start ticking gets: a clock of entries (an
    /// entity whose `tick_seq` is below a value read earlier was ticking by then).
    #[must_use]
    pub fn next_tick_seq(&self) -> u64 {
        u64::from(self.next_seq)
    }

    /// Still in the level (removed entities leave the tick list; [`Tracker::tick`] purges them).
    fn member(&self, id: i32) -> bool {
        Some(id) == self.store.self_id
            || self.store.map.contains_key(&id)
            || self.ghosts.contains_key(&id)
    }

    /// The ids of the ticking entities (the local player included) in the client's tick order
    /// (see [`Tracker::tick_seq`]).
    #[must_use]
    pub fn tick_order(&self) -> Vec<i32> {
        let mut v: Vec<(u32, i32)> = self
            .order
            .iter()
            .filter(|&(&id, _)| self.member(id))
            .map(|(&id, &q)| (q, id))
            .collect();
        v.sort_unstable();
        v.into_iter().map(|(_, id)| id).collect()
    }

    /// Re-checks tick list membership after positions changed (a move into or out of a loaded
    /// column), entering newcomers in id order.
    fn refresh_order(&mut self) {
        let me = self.store.self_id;
        let (map, ghosts) = (&self.store.map, &self.ghosts);
        self.order
            .retain(|id, _| Some(*id) == me || map.contains_key(id) || ghosts.contains_key(id));
        crate::store::shrink_map(&mut self.order);
        self.order_cap = self.order.capacity();
        let mut enter: Vec<i32> = Vec::new();
        let mut leave: Vec<i32> = Vec::new();
        for e in self.store.map.values() {
            let ticks = Some(e.id) == me
                || e.is_player()
                || self.chunks.contains_key(&chunk_of(e.pos))
                || self.ghosts.contains_key(&e.id);
            match (ticks, self.order.contains_key(&e.id)) {
                (true, false) => enter.push(e.id),
                (false, true) => leave.push(e.id),
                _ => {}
            }
        }
        for id in leave {
            self.order.remove(&id);
        }
        enter.sort_unstable();
        for id in enter {
            self.start_ticking(id);
        }
    }

    /// Keeps the client view's clocks of living entities from now on (off by default):
    /// [`Entity::position_tick`], [`Entity::spawn_tick`], [`Entity::last_hurt_tick`] and
    /// [`Entity::estimated_velocity`] (set the clock with [`Entities::set_tick`]). The drawn
    /// position needs nothing: on 26.x it is [`Entity::position`].
    pub fn track_client_motion(&mut self, on: bool) {
        self.store.set_client_motion(on);
    }

    /// `true` while [`Tracker::track_client_motion`] is on.
    #[must_use]
    pub fn tracks_client_motion(&self) -> bool {
        self.store.client_motion
    }

    /// The shared store, mutable for [`Entities::drain_events`].
    pub fn store_mut(&mut self) -> &mut Entities {
        &mut self.store
    }

    /// `true` when this tracker wants packet `id` (for a `PacketFilter`).
    #[inline]
    #[must_use]
    pub fn wants(&self, id: i32) -> bool {
        self.wanted.contains(id)
    }

    /// Every packet id this tracker wants.
    pub fn packet_ids(&self) -> impl Iterator<Item = i32> + '_ {
        self.wanted.iter()
    }

    /// `true` when the chunk column holding `p` is loaded (its entities tick).
    #[must_use]
    pub fn chunk_loaded(&self, p: [f64; 3]) -> bool {
        self.chunks.contains_key(&chunk_of(p))
    }

    /// A chunk column became loaded (what a `map_chunk` packet does here; for a tracker started
    /// while chunks are already loaded): its entities tick again.
    pub fn mark_column_loaded(&mut self, x: i32, z: i32) {
        self.order_dirty = true;
        let k = chunk_key(x, z);
        let cap = self.chunks.capacity();
        let new = self.chunks.insert(k, ()).is_none();
        crate::store::after_insert(&mut self.chunks, cap);
        if new {
            let mut ids: Vec<i32> = self
                .store
                .map
                .values()
                .filter(|e| chunk_of(e.pos) == k)
                .map(|e| e.id)
                .collect();
            ids.sort_unstable();
            for id in ids {
                self.start_ticking(id);
            }
        }
        if !self.ghosts.is_empty() {
            // startTicking: the column's entities take their ids' tick list slots.
            for e in self.store.map.values() {
                if chunk_of(e.pos) == k {
                    self.ghosts.remove(&e.id);
                }
            }
        }
    }

    /// A chunk column was unloaded (`unload_chunk`): its entities stop ticking.
    pub fn mark_column_unloaded(&mut self, x: i32, z: i32) {
        self.order_dirty = true;
        let k = chunk_key(x, z);
        self.chunks.remove(&k);
        self.column_unloaded(k);
    }

    fn column_unloaded(&mut self, k: u64) {
        let me = self.store.self_id;
        let leave: Vec<i32> = self
            .store
            .map
            .values()
            .filter(|e| Some(e.id) != me && !e.is_player() && chunk_of(e.pos) == k)
            .map(|e| e.id)
            .collect();
        for id in leave {
            self.order.remove(&id);
        }
        crate::store::shrink_map(&mut self.order);
        self.order_cap = self.order.capacity();
        crate::store::shrink_map(&mut self.chunks);
    }

    /// `ClientLevel.isTickingEntity`: players always tick, other entities while their chunk
    /// column is loaded.
    #[must_use]
    pub fn is_ticking(&self, e: &Entity) -> bool {
        e.is_player()
            || self.chunks.contains_key(&chunk_of(e.pos))
            || self.ghosts.contains_key(&e.id)
    }

    /// Whether vanilla's crosshair pick can hit `e`: its type is pickable (`isPickable`), it is
    /// not an armor stand marker, and not a spectator (players: tab list game mode 3).
    #[must_use]
    pub fn pickable(&self, e: &Entity) -> bool {
        let Some(t) = e.m.td else { return false };
        if !t.is_pickable() {
            return false;
        }
        if t.flags_meta.is_some() && e.m.stand_flags & 0x10 != 0 {
            return false;
        }
        !(e.is_player() && self.player_spectator(e))
    }

    /// [`Tracker::is_spectator`] of a player entity, out of line: callers that test every
    /// entity pay only the player check.
    #[inline(never)]
    fn player_spectator(&self, e: &Entity) -> bool {
        game_mode(self.store.tabs(), e) == Some(3)
    }

    /// The game mode vanilla's client knows for player entity `e`
    /// (`AbstractClientPlayer.getPlayerInfo`): its tab-list entry (full list or
    /// [`Config::player_names`]); an entity that already looked its entry up keeps that entry's
    /// last game mode after the entry left the tab list. `None` for other entities, or without a
    /// tab list.
    #[must_use]
    pub fn game_mode(&self, e: &Entity) -> Option<i32> {
        if !e.is_player() {
            return None;
        }
        game_mode(self.store.tabs(), e)
    }

    /// `isSpectator` of a player entity (game mode 3, see [`Tracker::game_mode`]): spectators are
    /// not pickable, not pushable and never on the ground. `false` for other entities.
    #[must_use]
    pub fn is_spectator(&self, e: &Entity) -> bool {
        e.is_player() && self.player_spectator(e)
    }

    /// `getScoreboardName` (what team rules match): a player's profile name (the tab-list entry
    /// it spawned with, kept after the entry left), else `None`; vanilla uses the UUID string
    /// for other entities. Needs the full tab list or [`Config::player_names`].
    #[must_use]
    pub fn scoreboard_name<'a>(&'a self, e: &'a Entity) -> Option<&'a str> {
        if !e.is_player() {
            return None;
        }
        if let Some(n) = e.links.as_ref().and_then(|l| l.profile_name.as_deref()) {
            return Some(n);
        }
        let t = self.store.tab(&e.uuid)?;
        (e.m.info_gen == 0 || t.generation == e.m.info_gen).then_some(t.name)
    }

    /// One client tick of the tracked entities (`ClientLevel.tickEntities`): every entity in a
    /// loaded chunk takes one interpolation step and one head-rotation step; passengers tick
    /// right after their vehicle (when they are in the tick list or players) and are then put on
    /// their seat (`rideTick`: no client motion, the tick, `positionRider`). Then the level's
    /// game time goes one up (`ClientLevel.tickTime`; the tracker does not see a frozen tick
    /// rate, which stops it). Call it once per
    /// client tick, **after** the tick's crosshair pick (see the module docs). Assumes the
    /// moved interpolation target never collides; use [`Tracker::tick_with`] for vanilla's check.
    pub fn tick(&mut self) {
        self.tick_with(|_, _| true);
    }

    /// [`Tracker::tick`] with vanilla's collision test: when an entity moved since its last
    /// interpolation step (a snap, a teleport, a bed position), the step first moves the target
    /// along, but only if `no_collision(entity, box)` says the entity's box at the moved target
    /// (`[min_x, min_y, min_z, max_x, max_y, max_z]`) is free (`Level.noCollision`: blocks,
    /// collidable entities, world border).
    pub fn tick_with(&mut self, no_collision: impl FnMut(&Entity, [f64; 6]) -> bool) {
        self.tick_in(no_collision, |_| None);
    }

    /// [`Tracker::tick_with`] with the world's beds (`sleep_height` as in
    /// [`Tracker::apply_body_in`]): since 26.3 a living entity's first tick wakes it up
    /// (`LivingEntity.stopSleeping`: standing pose, no sleeping position) when its sleeping
    /// position has no bed. Before 26.3 `sleep_height` is not called.
    pub fn tick_in(
        &mut self,
        mut no_collision: impl FnMut(&Entity, [f64; 6]) -> bool,
        mut sleep_height: impl FnMut([i32; 3]) -> Option<f64>,
    ) {
        // The full membership re-check, only when packets were applied since the last one.
        if std::mem::take(&mut self.order_dirty) {
            self.refresh_order();
        }
        // TickRateManager.tick (Minecraft.tick, before the level ticks): a frozen level ticks
        // only players and the entities that carry one.
        let runs = !(self.frozen | (self.frozen_steps > 0)) || self.tick_rate_step();
        // Some entity rides: passengers tick after their vehicle (out of line).
        if self.store.riders != 0 {
            // The closures move (by value): taking their address here would keep the caller's
            // captures in memory on the plain path too.
            self.tick_riding(no_collision, sleep_height);
            self.game_time = self.game_time.wrapping_add(i64::from(runs));
            return;
        }
        let early = std::mem::take(&mut self.early);
        // Entities whose column changed in this tick (interpolation steps).
        let mut moved: Vec<i32> = Vec::new();
        let me = self.store.self_id;
        let chunks = &self.chunks;
        let mut discard: Vec<i32> = Vec::new();
        for e in self.store.map.values_mut() {
            if e.m.flag(st::SETTLED)
                || Some(e.id) == me
                || (!early.is_empty() && early.contains(&e.id))
            {
                continue;
            }
            if !e.is_player() && !chunks.contains_key(&chunk_of(e.pos)) {
                continue;
            }
            if !self.ghosts.is_empty() {
                self.ghosts.remove(&e.id);
            }
            if e.ty == EntityType::Registry(data::ITEM) && e.m.item_count <= 0 {
                // ItemEntity.tick: an empty stack discards the entity.
                discard.push(e.id);
                continue;
            }
            if e.is_player() {
                let tabs = crate::store::Tabs {
                    players: &self.store.players,
                    lite: &self.store.lite,
                    long_names: &self.store.long_names,
                };
                player_tick(e, tabs);
            }
            let before = chunk_of(e.pos);
            let side = (
                &mut self.store.stepped,
                &mut self.store.sleeping,
                &mut self.store.motions,
                (&self.store.camel_pose, self.game_time),
            );
            tick_entity(e, side, &mut sleep_height, false, &mut no_collision);
            if chunk_of(e.pos) != before {
                moved.push(e.id);
            }
        }
        for id in discard {
            self.store.remove(id);
        }
        // Moves made by the tick (interpolation): only when some entity changed its column.
        if !moved.is_empty() {
            self.refresh_order();
        }
        // ClientLevel.tick (after tickEntities): tickTime, while the level runs normally.
        self.game_time = self.game_time.wrapping_add(i64::from(runs));
    }

    /// `TickRateManager.tick` of a frozen level or one with frozen steps left: whether the
    /// level runs this tick (`runsNormally`: not frozen, or a step left, which this tick uses).
    /// When it does not, the entities `ClientLevel.tickEntities` skips
    /// (`TickRateManager.isEntityFrozen`: not a player and carrying no player, passengers
    /// excepted: their vehicle ticks them) are skipped once, as entities
    /// [`Tracker::tick_early`] ticked are.
    #[cold]
    #[inline(never)]
    fn tick_rate_step(&mut self) -> bool {
        let runs = !self.frozen || self.frozen_steps > 0;
        if self.frozen_steps > 0 {
            self.frozen_steps -= 1;
        }
        if !runs {
            let frozen: Vec<i32> = self
                .store
                .map
                .values()
                .filter(|e| !e.rides() && !e.is_player() && !self.carries_player(e))
                .map(|e| e.id)
                .collect();
            self.early.extend(frozen);
        }
        runs
    }

    /// `Entity.countPlayerPassengers() > 0`: a player among `e`'s passengers, theirs, ...
    fn carries_player(&self, e: &Entity) -> bool {
        let mut stack: Vec<(i32, u8)> = e.passengers().iter().map(|&p| (p, 0)).collect();
        while let Some((p, depth)) = stack.pop() {
            let Some(q) = self.store.map.get(&p) else {
                continue;
            };
            if q.is_player() {
                return true;
            }
            if depth < 16 {
                stack.extend(q.passengers().iter().map(|&r| (r, depth + 1)));
            }
        }
        false
    }

    /// `ClientLevel.tickEntities` over the entities that are not passengers while some entity
    /// rides (passengers are skipped; the vehicles whose passengers tick after them are listed
    /// in `roots`). `moved`: the entities whose column changed.
    fn riding_loop<N: FnMut(&Entity, [f64; 6]) -> bool>(
        &mut self,
        early: &[i32],
        carrying: &[i32],
        no_collision: &mut N,
        sleep_height: &mut dyn FnMut([i32; 3]) -> Option<f64>,
        moved: &mut Vec<i32>,
        roots: &mut Vec<i32>,
    ) {
        let me = self.store.self_id;
        let chunks = &self.chunks;
        let mut discard: Vec<i32> = Vec::new();
        for e in self.store.map.values_mut() {
            // `tickEntities` skips passengers: their vehicle ticks them (`tick_riding`).
            if e.rides() {
                continue;
            }
            // A settled vehicle still ticks its passengers.
            let settled = e.m.flag(st::SETTLED);
            if (settled && e.passengers().is_empty())
                || Some(e.id) == me
                || (!early.is_empty() && early.contains(&e.id))
            {
                continue;
            }
            if !e.is_player() && !chunks.contains_key(&chunk_of(e.pos)) {
                continue;
            }
            if !self.ghosts.is_empty() {
                self.ghosts.remove(&e.id);
            }
            if e.ty == EntityType::Registry(data::ITEM) && e.m.item_count <= 0 {
                // ItemEntity.tick: an empty stack discards the entity.
                discard.push(e.id);
                continue;
            }
            if !e.passengers().is_empty() {
                roots.push(e.id);
                if settled {
                    continue;
                }
            }
            if e.is_player() {
                let tabs = crate::store::Tabs {
                    players: &self.store.players,
                    lite: &self.store.lite,
                    long_names: &self.store.long_names,
                };
                player_tick(e, tabs);
            }
            let c = !carrying.is_empty() && carrying.contains(&e.id);
            let before = chunk_of(e.pos);
            let side = (
                &mut self.store.stepped,
                &mut self.store.sleeping,
                &mut self.store.motions,
                (&self.store.camel_pose, self.game_time),
            );
            tick_entity(e, side, sleep_height, c, no_collision);
            if chunk_of(e.pos) != before {
                moved.push(e.id);
            }
        }
        for id in discard {
            self.store.remove(id);
        }
    }

    /// Vehicles whose first passenger is a mob (their body control skips the idle turn).
    fn carrying(&self) -> Vec<i32> {
        let mut carrying: Vec<i32> = Vec::new();
        for e in self.store.map.values() {
            if let Some(v) = e.vehicle()
                && e.m.td.is_some_and(|t| t.flags & type_flags::MOB != 0)
                && self
                    .store
                    .map
                    .get(&v)
                    .is_some_and(|v| v.passengers().first() == Some(&e.id))
            {
                carrying.push(v);
            }
        }
        carrying
    }

    /// The entity's tick list number (`u32::MAX` when it is not a member).
    fn seq_of(&self, id: i32) -> u32 {
        self.order.get(&id).copied().unwrap_or(u32::MAX)
    }

    /// [`Tracker::tick_in`] while some entity rides: the entities that are not passengers tick
    /// (`tickNonPassenger`), then after each vehicle its passengers, depth first
    /// (`tickPassenger`, [`Tracker::ride_tick`]). Tick list membership then follows every
    /// position change in vanilla's order: by the tick list place of the root vehicle, then in
    /// the order the moves happened under it.
    #[cold]
    #[inline(never)]
    fn tick_riding<N: FnMut(&Entity, [f64; 6]) -> bool>(
        &mut self,
        mut no_collision: N,
        mut sleep_height: impl FnMut([i32; 3]) -> Option<f64>,
    ) {
        let (no_collision, sleep_height) = (&mut no_collision, &mut sleep_height);
        let early = std::mem::take(&mut self.early);
        let early = &early[..];
        let carrying = self.carrying();
        let mut moved: Vec<i32> = Vec::new();
        let mut roots: Vec<i32> = Vec::new();
        self.riding_loop(
            early,
            &carrying,
            no_collision,
            sleep_height,
            &mut moved,
            &mut roots,
        );
        // The local player ticks its own passengers (its position is not tracked here: they
        // tick but are not seated).
        let me = self.store.self_id;
        if let Some(me) = me
            && let Some(e) = self.store.map.get(&me)
            && !e.rides()
            && !e.passengers().is_empty()
        {
            roots.push(me);
        }
        let mut events: Vec<(u32, u32, i32, u64)> = moved
            .iter()
            .filter_map(|&id| {
                let e = self.store.map.get(&id)?;
                Some((self.seq_of(id), 0, id, chunk_of(e.pos)))
            })
            .collect();
        for root in roots {
            let seq = self.seq_of(root);
            let mut n = 1;
            let ride = RideTick {
                early,
                carrying: &carrying,
                seat: Some(root) != me,
            };
            self.ride_tick(root, &ride, no_collision, sleep_height, &mut |id, c| {
                events.push((seq, n, id, c));
                n += 1;
            });
        }
        events.sort_by_key(|&(seq, n, _, _)| (seq, n));
        for (_, _, id, c) in events {
            self.moved_to(id, c);
        }
    }

    /// Tick list membership after entity `id` moved into column `c` (`onMove` of its section:
    /// it starts ticking at the end of the list or stops).
    fn moved_to(&mut self, id: i32, c: u64) {
        if Some(id) == self.store.self_id
            || self.ghosts.contains_key(&id)
            || self.store.map.get(&id).is_none_or(Entity::is_player)
        {
            return;
        }
        if self.chunks.contains_key(&c) {
            self.start_ticking(id);
        } else {
            self.order.remove(&id);
        }
    }

    /// `tickPassenger` of every passenger of `v`, in list order and depth first: a passenger
    /// ticks only when it is a player or in the tick list (`rideTick`: no client motion, its
    /// own tick, then `positionRider`). `moved(id, column)` is called for every column change,
    /// in the order they happen (the interpolation step, then the seat).
    fn ride_tick<N: FnMut(&Entity, [f64; 6]) -> bool>(
        &mut self,
        v: i32,
        ride: &RideTick<'_>,
        no_collision: &mut N,
        sleep_height: &mut dyn FnMut([i32; 3]) -> Option<f64>,
        moved: &mut dyn FnMut(i32, u64),
    ) {
        let mut stack: Vec<(i32, usize, u8)> = vec![(v, 0, 0)];
        let me = self.store.self_id;
        let mut discard: Vec<i32> = Vec::new();
        while let Some(top) = stack.last_mut() {
            let (v, i, depth) = *top;
            top.1 += 1;
            let Some(&p) = self.store.map.get(&v).and_then(|e| e.passengers().get(i)) else {
                stack.pop();
                continue;
            };
            if Some(p) == me || ride.early.contains(&p) {
                continue;
            }
            let ticks = self.order.contains_key(&p);
            let Some(e) = self.store.map.get_mut(&p) else {
                continue;
            };
            if e.vehicle() != Some(v) || !(ticks || e.is_player()) {
                continue;
            }
            if e.ty == EntityType::Registry(data::ITEM) && e.m.item_count <= 0 {
                // ItemEntity.tick (through rideTick): an empty stack discards the entity.
                discard.push(p);
                continue;
            }
            if e.is_player() {
                let tabs = crate::store::Tabs {
                    players: &self.store.players,
                    lite: &self.store.lite,
                    long_names: &self.store.long_names,
                };
                player_tick(e, tabs);
            }
            // rideTick: setDeltaMovement(ZERO) before the tick.
            if !self.store.motions.is_empty() {
                self.store.motions.remove(&p);
            }
            let before = chunk_of(e.pos);
            let side = (
                &mut self.store.stepped,
                &mut self.store.sleeping,
                &mut self.store.motions,
                (&self.store.camel_pose, self.game_time),
            );
            let c = !ride.carrying.is_empty() && ride.carrying.contains(&p);
            tick_entity(e, side, sleep_height, c, no_collision);
            let stepped = chunk_of(e.pos);
            if stepped != before {
                moved(p, stepped);
            }
            if ride.seat {
                self.seat_one(v, i, p, stepped, moved);
            }
            if depth < 16 {
                stack.push((p, 0, depth + 1));
            }
        }
        for id in discard {
            self.store.remove(id);
        }
    }

    /// `positionRider`: puts passenger `p` (index `i` of `v`'s passengers, now in column `was`)
    /// on its seat.
    fn seat_one(&mut self, v: i32, i: usize, p: i32, was: u64, moved: &mut dyn FnMut(i32, u64)) {
        let (Some(ve), Some(pe)) = (self.store.map.get(&v), self.store.map.get(&p)) else {
            return;
        };
        let clock = PoseClock {
            game_time: self.game_time,
            last_change: self.store.camel_pose.get(&v).copied().unwrap_or(0),
        };
        let s = seat(ve, i, pe, clock);
        let body = (pe.living && copies_body(ve)).then_some(ve.m.body_yaw);
        let boat =
            ve.m.td
                .filter(|t| boat_kind(t).is_some())
                .map(|t| (t, ve.yaw, ve.passengers().len()));
        let Some(e) = self.store.map.get_mut(&p) else {
            return;
        };
        e.pos = s;
        if let Some(b) = body {
            e.m.body_yaw = b;
        }
        // AbstractBoat.positionRider: the boat turns its passenger.
        if let Some(b) = boat {
            boat_turn(b, e);
        }
        // A rider moves with its vehicle: never settled.
        e.m.set_flag(st::SETTLED, false);
        let c = chunk_of(s);
        if c != was {
            moved(p, c);
        }
    }

    /// Ticks entity `id` now, ahead of the rest of this client tick (a vehicle ticks before
    /// its passenger: the local player riding a vehicle the server moves reads where the vehicle
    /// is after its tick); its other passengers tick and are seated right after it, as in
    /// vanilla. The next [`Tracker::tick_with`] skips them once. Returns its position after the
    /// tick (`None`: not tracked).
    pub fn tick_early(
        &mut self,
        id: i32,
        mut no_collision: impl FnMut(&Entity, [f64; 6]) -> bool,
    ) -> Option<[f64; 3]> {
        if self.store.riders != 0 {
            return self.tick_early_riding(id, no_collision);
        }
        let again = self.early.contains(&id);
        let e = self.store.map.get_mut(&id)?;
        if !again
            && !e.m.flag(st::SETTLED)
            && (e.is_player() || self.chunks.contains_key(&chunk_of(e.pos)))
        {
            let side = (
                &mut self.store.stepped,
                &mut self.store.sleeping,
                &mut self.store.motions,
                (&self.store.camel_pose, self.game_time),
            );
            tick_entity(e, side, &mut |_| None, false, &mut no_collision);
        }
        if !self.early.contains(&id) {
            self.early.push(id);
        }
        Some(e.pos)
    }

    /// [`Tracker::tick_early`] while some entity rides: the vehicle's passengers tick and are
    /// seated right after it (their tick list membership follows at once); the next tick skips
    /// them with the vehicle.
    #[cold]
    #[inline(never)]
    fn tick_early_riding<N: FnMut(&Entity, [f64; 6]) -> bool>(
        &mut self,
        id: i32,
        mut no_collision: N,
    ) -> Option<[f64; 3]> {
        let no_collision = &mut no_collision;
        let again = self.early.contains(&id);
        let e = self.store.map.get_mut(&id)?;
        let ticks = e.is_player() || self.chunks.contains_key(&chunk_of(e.pos));
        if !again && !e.m.flag(st::SETTLED) && ticks {
            let side = (
                &mut self.store.stepped,
                &mut self.store.sleeping,
                &mut self.store.motions,
                (&self.store.camel_pose, self.game_time),
            );
            tick_entity(e, side, &mut |_| None, false, no_collision);
        }
        let carries = !e.passengers().is_empty();
        if !self.early.contains(&id) {
            self.early.push(id);
        }
        if !again && ticks && carries {
            self.tick_early_riders(id, no_collision);
        }
        self.store.map.get(&id).map(|e| e.pos)
    }

    /// The passengers of a vehicle ticked by [`Tracker::tick_early`]: ticked and seated now.
    fn tick_early_riders<N: FnMut(&Entity, [f64; 6]) -> bool>(
        &mut self,
        id: i32,
        no_collision: &mut N,
    ) {
        let carrying = self.carrying();
        let mut events: Vec<(i32, u64)> = Vec::new();
        let ride = RideTick {
            early: &[],
            carrying: &carrying,
            seat: true,
        };
        self.ride_tick(id, &ride, no_collision, &mut |_| None, &mut |p, c| {
            events.push((p, c));
        });
        // The next tick skips the whole subtree with the vehicle (it is in `early`).
        for (p, c) in events {
            self.moved_to(p, c);
        }
    }

    /// Re-seats the passengers of vehicle `id`, depth first, after the client moved it (no
    /// tick). Their tick list membership is re-checked at the next tick.
    #[cold]
    #[inline(never)]
    fn reseat(&mut self, id: i32) {
        let me = self.store.self_id;
        let mut stack: Vec<(i32, u8)> = vec![(id, 0)];
        let mut dirty = false;
        while let Some((v, depth)) = stack.pop() {
            let n = self.store.map.get(&v).map_or(0, |e| e.passengers().len());
            for i in 0..n {
                let Some(&p) = self.store.map.get(&v).and_then(|e| e.passengers().get(i)) else {
                    break;
                };
                let Some(was) = self
                    .store
                    .map
                    .get(&p)
                    .filter(|e| Some(p) != me && e.vehicle() == Some(v))
                    .map(|e| chunk_of(e.pos))
                else {
                    continue;
                };
                self.seat_one(v, i, p, was, &mut |_, _| dirty = true);
                if depth < 16 {
                    stack.push((p, depth + 1));
                }
            }
        }
        self.order_dirty |= dirty;
    }

    /// The local player pushed entity `id` (`Entity.push(Entity)` of the player's box against
    /// the entity's, from the entity's tick): `delta` (x, z) is added to its client motion
    /// ([`Entities::client_motion`]) when its type is one of [`Config::motion_types`] (others:
    /// nothing). The caller decides whether the entity is pushable (no passengers, alive, not on
    /// a climbable).
    pub fn push_motion(&mut self, id: i32, delta: [f64; 2]) {
        self.store.push_motion(id, delta);
    }

    /// The living mount the bot steers (`None`: none): vanilla moves it on the client and only
    /// keeps the server's relative moves and position syncs of it as the packet base (as for a
    /// boat the bot steers, which the tracker knows from the passengers).
    pub fn set_steered(&mut self, id: Option<i32>) {
        self.store.steered = id;
    }

    /// The client moved its copy of vehicle `id` itself (a vehicle the bot steers): position,
    /// rotation and ground flag become the client's, so an interpolation after the bot stops
    /// steering starts from there, as in vanilla. Its other passengers are seated on the new
    /// position (`positionRider`). `false`: not tracked.
    pub fn client_moved(
        &mut self,
        id: i32,
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
        on_ground: bool,
    ) -> bool {
        if !self.client_pushed(id, pos, on_ground) {
            return false;
        }
        if let Some(e) = self.store.map.get_mut(&id) {
            e.yaw = yaw;
            e.pitch = pitch;
        }
        // positionRider: the other passengers sit on the moved vehicle.
        if self.store.riders != 0 {
            self.reseat(id);
        }
        true
    }

    /// A moving piston moved the client copy of entity `id` (`PistonMovingBlockEntity` moves the
    /// client's copies itself, outside its packets): its position becomes `pos` and its ground
    /// flag `on_ground` (a vertical piston move sets it). An interpolation in progress goes on
    /// from there: its next step moves the target by the same delta when that is free, as
    /// after any other move. `false`: not tracked.
    pub fn client_pushed(&mut self, id: i32, pos: [f64; 3], on_ground: bool) -> bool {
        let Some(e) = self.store.map.get_mut(&id) else {
            return false;
        };
        if chunk_of(e.pos) != chunk_of(pos) {
            self.order_dirty = true;
        }
        e.pos = pos;
        e.on_ground = on_ground;
        e.m.set_flag(st::SETTLED, false);
        true
    }

    /// The client ran entity `id`'s own tick itself (the client-side physics of a projectile,
    /// item, experience orb, primed TNT or falling block, `ghast_physics::modern`): its
    /// position, motion ([`Entity::velocity`] is then the client copy's `getDeltaMovement`),
    /// rotation and ground flag become the client's. Call it after [`Tracker::tick`] (vanilla's
    /// `commonTick` interpolation step comes before the entity's own tick); an interpolation in
    /// progress goes on from the new position as after any other move. `false`: not tracked.
    pub fn client_simulated(
        &mut self,
        id: i32,
        pos: [f64; 3],
        vel: [f64; 3],
        rot: [f32; 2],
        on_ground: bool,
    ) -> bool {
        if !self.client_pushed(id, pos, on_ground) {
            return false;
        }
        if let Some(e) = self.store.map.get_mut(&id) {
            e.velocity = vel;
            e.yaw = rot[0];
            e.pitch = rot[1];
        }
        true
    }

    /// 26.3 `Entity.recordMovement` of a client-simulated entity (`MoveSimulationType`
    /// `SERVER_AND_CLIENT`): its own tick moved it by `delta` (one `Entity.move`), and an
    /// interpolation in progress takes the move over at once
    /// (`AbstractInterpolationHandler.applyPredictedMovement`): the target moves by `delta` when
    /// `no_collision(entity, box)` says the entity's box there is free, and the next step does
    /// not count the move again. Call it after [`Tracker::client_simulated`], once per move.
    /// `false`: not tracked.
    pub fn client_predicted_move(
        &mut self,
        id: i32,
        delta: [f64; 3],
        mut no_collision: impl FnMut(&Entity, [f64; 6]) -> bool,
    ) -> bool {
        let Some(e) = self.store.map.get_mut(&id) else {
            return false;
        };
        if e.m.steps == 0 {
            return true;
        }
        let t = e.m.target;
        let moved = [t[0] + delta[0], t[1] + delta[1], t[2] + delta[2]];
        let bb = dimensions(e).map(|dm| {
            let b = dm.bounding_box(moved[0], moved[1], moved[2]);
            [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z]
        });
        if bb.is_none_or(|bb| no_collision(&*e, bb)) {
            e.m.target = moved;
        }
        let p = e.m.prev;
        e.m.prev = [p[0] + delta[0], p[1] + delta[1], p[2] + delta[2]];
        true
    }

    /// The client's own tick discarded entity `id` (a primed TNT whose fuse ran out, a fishing
    /// bobber without its player owner, a falling block of air): it leaves the client level as
    /// in vanilla, with a [`Event::Removed`] when events are on. `false`: not tracked (or our own
    /// entity).
    pub fn client_discarded(&mut self, id: i32) -> bool {
        let removed = self.store.remove(id);
        if removed {
            self.order_dirty = true;
        }
        removed
    }

    /// Applies one clientbound play packet.
    ///
    /// # Errors
    /// A malformed body (multi-entry packets may be partly applied).
    pub fn apply(&mut self, raw: &RawPacket) -> Result<Applied, DecodeError> {
        self.apply_body(raw.id, &raw.body)
    }

    /// [`Tracker::apply`] with the packet id and body.
    ///
    /// # Errors
    /// See [`Tracker::apply`].
    pub fn apply_body(&mut self, packet_id: i32, body: &Bytes) -> Result<Applied, DecodeError> {
        self.apply_body_in(packet_id, body, &mut |_| None)
    }

    /// [`Tracker::apply_body`] with the world's beds: `sleep_height(bed)` is the sleep height of
    /// the bed block at `bed` (`AbstractBedBlock.getSleepHeight`: the top of its shape, 0.5625 for
    /// a bed), `None` when there is no bed there. Since 26.3 a sleeping position moves a living
    /// entity onto the bed (`y + height + 0.125`) only when a bed is there, and its first tick
    /// wakes it up when none is (see [`Tracker::tick_in`]); [`Tracker::apply_body`] assumes no
    /// beds. Before 26.3 the client puts the entity at `y + 0.6875` without looking, and
    /// `sleep_height` is not called.
    ///
    /// # Errors
    /// See [`Tracker::apply`].
    pub fn apply_body_in(
        &mut self,
        packet_id: i32,
        body: &Bytes,
        sleep_height: &mut dyn FnMut([i32; 3]) -> Option<f64>,
    ) -> Result<Applied, DecodeError> {
        if !self.wants(packet_id) {
            return Ok(Applied::NotEntityPacket);
        }
        if packet_id == id::UPDATE_TIME {
            // ClientLevel.setTimeFromServer: the body starts with the game time.
            self.game_time = Reader::new(body).read_i64()?;
            return Ok(Applied::Ignored);
        }
        if packet_id == id::SET_TICKING_STATE {
            // handleTickingState: the tick rate (not read here), then the frozen flag.
            let mut r = Reader::new(body);
            r.read_f32()?;
            self.frozen = r.read_bool()?;
            return Ok(Applied::Ignored);
        }
        if packet_id == id::STEP_TICK {
            // handleTickingStep: TickRateManager.setFrozenTicksToRun.
            self.frozen_steps = Reader::new(body).read_varint()?;
            return Ok(Applied::Ignored);
        }
        // A packet that moves one entity: its tick list membership follows the move at once
        // (the entity section changes in setPos), in packet order.
        let mover = matches!(
            packet_id,
            id::REL_ENTITY_MOVE
                | id::ENTITY_MOVE_LOOK
                | id::SYNC_ENTITY_POSITION
                | id::ENTITY_TELEPORT
                | id::ENTITY_LOOK
                | id::ENTITY_VELOCITY
                | id::ENTITY_METADATA
        )
        .then(|| Reader::new(body).read_varint().ok())
        .flatten();
        let out = self.apply_inner(packet_id, body, sleep_height);
        self.order_dirty = true;
        if let Some(eid) = mover {
            self.refresh_one(eid);
        }
        out
    }

    /// Tick list membership of one entity after it moved (`setPos` changes its section; a
    /// passenger's own position counts, its vehicle moves it only in the tick).
    fn refresh_one(&mut self, id: i32) {
        let Some(e) = self.store.map.get(&id) else {
            return;
        };

        if Some(id) == self.store.self_id || e.is_player() || self.ghosts.contains_key(&id) {
            return;
        }
        if self.chunks.contains_key(&chunk_of(e.pos)) {
            self.start_ticking(id);
        } else {
            self.order.remove(&id);
        }
    }

    fn apply_inner(
        &mut self,
        packet_id: i32,
        body: &Bytes,
        sleep_height: &mut dyn FnMut([i32; 3]) -> Option<f64>,
    ) -> Result<Applied, DecodeError> {
        let r = &mut Reader::new(body);
        let ticking = (&self.chunks, &self.ghosts);
        let s = &mut self.store;
        let changed = match packet_id {
            id::DAMAGE_EVENT => {
                // LivingEntity.handleDamageEvent: the hurt animation (other entities: nothing).
                let eid = r.read_varint()?;
                let _source_type = r.read_varint()?;
                let cause = r.read_varint()? - 1;
                let known = s.map.get(&eid).is_some_and(|e| e.living);
                if known {
                    s.hurt(eid, (cause >= 0).then_some(cause));
                }
                known
            }
            id::REL_ENTITY_MOVE => relative(s, r, true, false)?,
            id::ENTITY_MOVE_LOOK => relative(s, r, true, true)?,
            id::ENTITY_LOOK => relative(s, r, false, true)?,
            id::SYNC_ENTITY_POSITION => sync(s, r, ticking)?,
            id::ENTITY_TELEPORT => teleport(s, r)?,
            id::ENTITY_VELOCITY => {
                let eid = r.read_varint()?;
                let v = LpVec3::read(r)?.to_vec3();
                match s.map.get_mut(&eid) {
                    Some(e) => {
                        e.velocity = v;
                        let ty = e.ty;
                        if !s.config.motion_types.is_empty() {
                            // lerpMotion -> setDeltaMovement.
                            e.m.set_flag(st::SETTLED, false);
                            s.set_motion(eid, ty, v);
                        }
                        s.event(Event::Velocity(eid));
                        true
                    }
                    None => false,
                }
            }
            // 26.4 `handleAddEntityMotion`: `lerpMotion(getDeltaMovement() + impulse)` (the server
            // sends it before an explosion, whose packet no longer carries the knockback).
            p if WEIGHTS && p == ADD_ENTITY_MOTION => {
                let eid = r.read_varint()?;
                let d = LpVec3::read(r)?.to_vec3();
                match s.map.get_mut(&eid) {
                    Some(e) => {
                        let ty = e.ty;
                        let v = e.velocity;
                        e.velocity = [v[0] + d[0], v[1] + d[1], v[2] + d[2]];
                        if !s.config.motion_types.is_empty() {
                            e.m.set_flag(st::SETTLED, false);
                            let m = s.motions.get(&eid).copied().unwrap_or([0.0; 3]);
                            s.set_motion(eid, ty, [m[0] + d[0], m[1] + d[1], m[2] + d[2]]);
                        }
                        s.event(Event::Velocity(eid));
                        true
                    }
                    None => false,
                }
            }
            id::ENTITY_HEAD_ROTATION => {
                let eid = r.read_varint()?;
                let b = r.read_i8()?;
                match s.map.get_mut(&eid) {
                    // `lerpHeadTo(yRot, 3)`; a no-op for non-living entities.
                    Some(e) if living(e) => {
                        e.m.head_target = angle(b);
                        e.m.head_steps = 3;
                        e.m.set_flag(st::SETTLED, false);
                        true
                    }
                    _ => false,
                }
            }
            id::ENTITY_DESTROY => {
                let mut any = false;
                for_each_varint(r, |eid| any |= s.remove(eid))?;
                any
            }
            id::ANIMATION => {
                let eid = r.read_varint()?;
                let action = r.read_u8()?;
                if (action == 0 || action == 3) && s.map.contains_key(&eid) {
                    s.event(Event::Swing {
                        id: eid,
                        off_hand: action == 3,
                    });
                }
                false
            }
            id::ENTITY_STATUS => {
                let eid = r.read_i32()?;
                let status = r.read_i8()?;
                let keep = s.config.metadata;
                let known = match s.map.get_mut(&eid) {
                    Some(e) => {
                        // LivingEntity.handleEntityEvent(3): setHealth(0), die.
                        if status == 3 && e.living {
                            e.m.set_flag(st::DEAD, true);
                            if keep {
                                e.meta.set(meta::HEALTH, MetaValue::Float(0.0));
                            }
                        }
                        true
                    }
                    None => false,
                };
                if known {
                    s.event(Event::Status { id: eid, status });
                }
                known
            }
            id::SPAWN_ENTITY => {
                let eid = r.clone().read_varint()?;
                let old = s.map.get(&eid).map(|e| e.uuid);
                let (applied, slot) = spawn(s, r, &self.chunks)?;
                let now = self.store.map.get(&eid).map(|e| e.uuid);
                match slot {
                    TickSlot::Ghost(id) => {
                        // A refused spawn: its id's slot (kept if already a member). An entity
                        // it replaced left the tick list first (`ClientLevel.removeEntity`), so
                        // the ghost then enters at the end.
                        if old.is_some() {
                            self.order.remove(&id);
                        }
                        self.ghosts.insert(id, ());
                        self.start_ticking(id);
                    }
                    TickSlot::Taken(id) => {
                        // A new entity enters at the end (one over a known id removes the old
                        // one first); a ghost's slot keeps its place.
                        if self.ghosts.remove(&id).is_none() {
                            self.order.remove(&id);
                        }
                        self.start_ticking(id);
                    }
                    TickSlot::None => {
                        if old.is_some() && now != old {
                            self.order.remove(&eid);
                        }
                    }
                }
                return Ok(applied);
            }
            id::ATTACH_ENTITY => {
                let eid = r.read_i32()?;
                let holder = r.read_i32()?;
                s.leash(eid, (holder != 0).then_some(holder))
            }
            id::SET_PASSENGERS => {
                let vehicle = r.read_varint()?;
                let start = r.position();
                for_each_varint(r, |_| {})?;
                let mut again = Reader::new(body);
                again.skip(start)?;
                if !s.map.contains_key(&vehicle) {
                    return Ok(Applied::Ignored);
                }
                let n = again.read_varint()?.max(0);
                let ids = (0..n).map_while(|_| again.read_varint().ok());
                let r = s.set_passengers(vehicle, ids);
                // startRiding: setPose(STANDING) of every passenger mounted (its dimensions
                // follow at once); a horse-family vehicle turns it to its view
                // (`AbstractHorse.addPassenger`).
                if let Some(v) = s.map.get(&vehicle)
                    && !v.passengers().is_empty()
                {
                    let snap = horse(v).then(|| view_at_frame_start(v));
                    for p in v.passengers().to_vec() {
                        if let Some(e) = s.map.get_mut(&p) {
                            if e.m.pose != 0 {
                                stand_up(e);
                            }
                            if let Some((head, pitch)) = snap {
                                snap_to_vehicle(e, head, pitch);
                            }
                        }
                    }
                }
                // Riding changes the body turn of mob vehicles: let every entity tick again.
                for e in s.map.values_mut() {
                    e.m.set_flag(st::SETTLED, false);
                }
                r
            }
            id::COLLECT => {
                let collected = r.read_varint()?;
                let collector = r.read_varint()?;
                let amount = r.read_varint()?;
                match s.map.get_mut(&collected) {
                    None => false,
                    Some(e) => {
                        let t = match e.ty {
                            EntityType::Registry(t) => t,
                            _ => u16::MAX,
                        };
                        let held = (t == data::ITEM)
                            .then(|| item_stack(e).map(|st| (st.id, st.count)))
                            .flatten();
                        let gone = match t {
                            data::ITEM => {
                                if e.m.item_count > 0 {
                                    e.m.item_count = e.m.item_count.wrapping_sub(amount);
                                    shrink_stack(e, amount);
                                }
                                e.m.item_count <= 0
                            }
                            data::EXPERIENCE_ORB => false,
                            _ => true,
                        };
                        s.picked_up(collected, collector, Some(amount), held, gone);
                        if gone {
                            s.remove(collected);
                        }
                        true
                    }
                }
            }
            id::ENTITY_METADATA => metadata(s, r, sleep_height)?,
            id::ENTITY_UPDATE_ATTRIBUTES => attributes(s, r)?,
            id::ENTITY_EQUIPMENT => {
                let eid = r.read_varint()?;
                if !s.config.equipment && !kept(s, eid) {
                    return Ok(Applied::Ignored);
                }
                let mut list: [Option<(usize, Option<Item>)>; 8] = Default::default();
                let mut n = 0;
                // Their components, only when they are kept (nothing is allocated otherwise).
                let keep = s.config.item_data;
                let mut gear = Vec::new();
                loop {
                    let b = r.read_u8()?;
                    let stack = read_stack(r)?;
                    if keep && n < list.len() {
                        let c = stack.as_ref().filter(|i| !i.components.is_empty());
                        gear.push((
                            b & 0x7F,
                            c.map(|i| {
                                let mut own = i.components.clone();
                                own.detach();
                                own
                            }),
                        ));
                    }
                    let item = stack.map(|i| Item {
                        id: i.id,
                        count: i.count,
                        damage: 0,
                        nbt: None,
                    });
                    if n < list.len() {
                        list[n] = Some((usize::from(b & 0x7F), item));
                        n += 1;
                    }
                    if b & 0x80 == 0 {
                        break;
                    }
                }
                match s.map.get_mut(&eid) {
                    Some(e) => {
                        let eq = e.equipment.get_or_insert_with(Default::default);
                        for (slot, item) in list.into_iter().flatten() {
                            if let Some(dst) = eq.get_mut(slot) {
                                *dst = item;
                            }
                        }
                        for (slot, c) in gear {
                            if usize::from(slot) < crate::EQUIPMENT_SLOTS {
                                e.set_gear(slot, c);
                            }
                        }
                        s.event(Event::Equipment(eid));
                        true
                    }
                    None => false,
                }
            }
            id::ENTITY_EFFECT => {
                let eid = r.read_varint()?;
                if !s.config.effects && !kept(s, eid) {
                    return Ok(Applied::Ignored);
                }
                let effect = Effect {
                    id: r.read_varint()?.saturating_add(1),
                    amplifier: r.read_varint()?.clamp(0, 255) as i16,
                    duration: r.read_varint()?,
                    flags: r.read_u8()?,
                };
                set_effect(s, eid, effect)
            }
            id::REMOVE_ENTITY_EFFECT => {
                let eid = r.read_varint()?;
                if !s.config.effects && !kept(s, eid) {
                    return Ok(Applied::Ignored);
                }
                let eff = r.read_varint()?.saturating_add(1);
                remove_effect(s, eid, eff)
            }
            id::PLAYER_INFO => {
                player_info(s, r)?;
                // Game modes feed Player.tick (spectators leave the ground).
                for e in s.map.values_mut() {
                    if e.is_player() {
                        e.m.set_flag(st::SETTLED, false);
                    }
                }
                true
            }
            id::PLAYER_REMOVE => {
                let n = r.read_varint()?;
                let n = r.check_count(i64::from(n), 16)?;
                for _ in 0..n {
                    let uuid = r.read_uuid()?;
                    let Some(t) = s.tab(&uuid) else {
                        continue;
                    };
                    let (gm, generation) = (t.game_mode, t.generation);
                    let name: Box<str> = Box::from(t.name);
                    // Player entities keep their profile (the name) and, once they looked the
                    // entry up, the tab list object (frozen game mode).
                    for e in s.map.values_mut() {
                        if e.m.info_gen == generation {
                            e.m.frozen_game_mode = gm as i8;
                        }
                        if e.is_player()
                            && e.uuid == uuid
                            && (e.m.info_gen == 0 || e.m.info_gen == generation)
                            && e.links.as_ref().is_none_or(|l| l.profile_name.is_none())
                        {
                            e.links_mut().profile_name = Some(name.clone());
                        }
                    }
                    s.tab_remove(&uuid);
                }
                s.tab_changed();
                true
            }
            id::MAP_CHUNK => {
                let (x, z) = (r.read_i32()?, r.read_i32()?);
                self.mark_column_loaded(x, z);
                return Ok(Applied::Ignored);
            }
            id::UNLOAD_CHUNK => {
                let k = r.read_i64()? as u64;
                self.chunks.remove(&k);
                self.column_unloaded(k);
                return Ok(Applied::Ignored);
            }
            id::LOGIN => {
                let p = Login::decode(r)?;
                s.clear();
                s.set_self(p.entity_id);
                self.chunks.clear();
                self.ghosts.clear();
                self.order.clear();
                self.start_ticking(p.entity_id);
                self.dimension = p.world_state.name.to_string();
                // A new level: its game time starts at 0, its tick rate manager runs.
                self.game_time = 0;
                (self.frozen, self.frozen_steps) = (false, 0);
                true
            }
            id::RESPAWN => {
                let p = Respawn::decode(r)?;
                // A new client player: effects and equipment reset; metadata is copied only with
                // the keep-entity-data flag (2), the attributes' modifiers with flag 1.
                if let Some(me) = s.self_id.and_then(|i| s.map.get_mut(&i)) {
                    me.clear_effects();
                    if p.copy_metadata & 1 == 0 {
                        me.respawn_max_health(true);
                    }
                    me.equipment = None;
                    if let Some(l) = &mut me.links {
                        l.gear.clear();
                    }
                    me.tidy_links();
                    if p.copy_metadata & 2 == 0 {
                        me.meta.clear();
                        me.m.set_flag(st::DEAD, false);
                    }
                }
                let me = s.self_id;
                if *p.world_state.name != *self.dimension {
                    s.clear();
                    self.chunks.clear();
                    self.ghosts.clear();
                    self.order.clear();
                    self.dimension = p.world_state.name.to_string();
                    // A new level: its game time starts at 0, its tick rate manager runs.
                    self.game_time = 0;
                    (self.frozen, self.frozen_steps) = (false, 0);
                } else if let Some(me) = me {
                    // The new player object is added after the others.
                    self.order.remove(&me);
                }
                if let Some(me) = me {
                    self.start_ticking(me);
                }
                true
            }
            _ => return Ok(Applied::NotEntityPacket),
        };
        Ok(if changed {
            Applied::Changed
        } else {
            Applied::Ignored
        })
    }
}
