//! 1.12.2: the chunk store and the vanilla-exact physics.

use ghast_protocol::{BlockPos, RawPacket};

use super::*;
use crate::common::{Abilities, Controls, Outbound, Pose, Teleport, Vec3};
use crate::hands::{BlockQuery, HeldItem};

// ---- 1.12.2: ghast-physics --------------------------------------------------------------

/// 1.12 blocks whose client `Block.onUse` answers a right click: the 1.8 list plus the 1.9 – 1.12
/// additions (command blocks, shulker boxes, structure block).
fn activates_1_12(id: u8) -> bool {
    ACTIVATED_1_8.contains(&id) || matches!(id, 137 | 210 | 211 | 219..=234 | 255)
}

/// The 1.12 ray box of a block: the oracle's selection bounds for static shapes; for shapes that
/// follow the neighbours the union of the actual collision boxes (an approximation of vanilla's
/// per-state outline, as for 1.16.5).
fn ray_1_12(w: &ghast_world::v1_12::World, x: i32, y: i32, z: i32) -> Option<[f64; 6]> {
    let s = w.block_state(x, y, z)?;
    let sel = s.selection();
    if !sel.can_collide {
        return None;
    }
    if sel.dependency == ghast_data::ShapeDependency::None {
        let b = sel.bounds;
        return Some([b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z]);
    }
    let local: Vec<ghast_data::Aabb> = ghast_physics::v1_12::collision_boxes(w, x, y, z)
        .iter()
        .map(|b| {
            let (fx, fy, fz) = (f64::from(x), f64::from(y), f64::from(z));
            ghast_data::Aabb::new(
                b.min_x - fx,
                b.min_y - fy,
                b.min_z - fz,
                b.max_x - fx,
                b.max_y - fy,
                b.max_z - fz,
            )
        })
        .collect();
    union(&local).or_else(|| {
        let b = sel.bounds;
        Some([b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z])
    })
}

/// 1.12.2: the chunk store and the vanilla-exact physics.
pub(crate) struct Sim12 {
    world: ghast_world::v1_12::World,
    player: ghast_physics::v1_12::PlayerState,
    packets: ghast_physics::Packets,
    force_step_position: ForceStepPosition,
    entities: Option<ghast_entity::v1_12::Tracker>,
    /// Block changes since the last drain (position, version raw state), when collected.
    updates: BlockUpdates,
    /// The session's last join and respawn packets: a tracker started mid-session replays
    /// them to learn our entity id and dimension.
    session: SessionPackets,
    /// The world keeps block entities.
    block_entities: bool,
    /// With entity tracking: the client side of the entities that push the player or are solid
    /// for it, and the teams' collision rules.
    near: Option<Box<Near12>>,
    /// The player's scoreboard name (team rules).
    profile_name: Box<str>,
    /// Entities push the player (`Client::entity_push`).
    entity_push: bool,
    /// Movement state beyond the player: gliding.
    ext: ghast_physics::v1_12::PlayerExt,
    /// Gliding: the server's flag 7 and the firework rockets attached to us.
    glide: Box<Glide12>,
    /// The extension state can act (an elytra, gliding, rockets): the tick takes
    /// [`Sim12::step_ext`] and the rockets tick after it.
    glide_on: bool,
    /// Movement recording ([`crate::Client::record`]).
    rec: Option<crate::record::Recorder>,
    /// The vehicle we ride (`set_passengers` naming us, with entity tracking): a boat or a
    /// living mount the client moves, or a minecart, llama or unsteered pig the server moves.
    ride: Option<Box<Ride12>>,
    /// The boat we left last (see [`LeftBoat12`]).
    left_boat: Option<Box<LeftBoat12>>,
    /// The rider's jump bar of a saddled horse (kept across rides, as the client player does).
    rider_jump: ghast_physics::v1_12::RiderJump,
    /// The movement attributes the server sent for the living mounts around (entity
    /// properties: movement speed, jump strength), read when we board one.
    mount_attrs: Vec<MountAttrs12>,
    /// We hold a carrot on a stick in either hand (a pig we ride follows it).
    carrot: bool,
    /// The answer to a server packet that goes out at once (`vehicle_move`).
    reply: Option<Outbound>,
    /// The flags byte (entity data index 0) the server last sent for our entity.
    server_flags: Option<u8>,
    /// Our living (hand) flags, entity data index 6, when a packet set them (taken per tick).
    living_flags: Option<u8>,
    /// The absorption the server last sent for our entity (player entity data; 0 before any).
    absorption: f32,
    /// `absorption` changed since the engine last took it.
    absorption_dirty: bool,
    /// The client world's map id counter (`getIntState("map")`): empty maps used since the
    /// world was made (join, a respawn into another dimension).
    maps: std::sync::atomic::AtomicI16,
    /// Blocks pistons move (the client runs the piston itself on a block-action packet).
    pistons: ghast_physics::v1_12::Pistons,
    /// World changes of the pistons, applied right away (kept to reuse the allocation).
    piston_edits: ghast_physics::v1_12::Edits,
    /// An unmodelled piston condition in the last movement step or the packets since
    /// ([`super::WorldView::piston_uncertain`]): the player's `ticks_alive` when it was raised (it
    /// holds while that counter has not moved on, so the plain tick never touches it).
    piston_uncertain_at: Option<i32>,
    /// Client ticks so far: the world time pistons compare (it advances by one per tick).
    piston_time: i64,
    /// The per-world-tick piston budget of the entities a piston moved that the near-entity
    /// model does not hold (armor stands, bats).
    piston_carry: Vec<(i32, ghast_physics::v1_12::PistonCarry)>,
}

/// The boat the player last left, as it was then: a boat the client does not move keeps its
/// turn (`yawVelocity`, never decayed) and paddle flags; boarded again before it ticked, it is
/// exactly this.
#[derive(Debug)]
struct LeftBoat12 {
    id: i32,
    /// The client tick count (the sim's `piston_time`) of the next tick after it left.
    tick: i64,
    boat: ghast_physics::v1_12::Boat,
}

/// The vehicle the player rides: its entity id and its client-side state.
#[derive(Debug)]
struct Ride12 {
    id: i32,
    seat: Seat12,
}

/// The boat the client moves, the minecart the server moves, or a living mount (the client
/// moves the horse family but the llama, and a pig while we hold its carrot on a stick).
#[derive(Debug)]
enum Seat12 {
    Boat(ghast_physics::v1_12::Boat),
    Cart(ghast_physics::v1_12::Minecart),
    Mount(Box<ghast_physics::v1_12::Mount>),
}

/// Attribute modifiers `(uuid, amount, operation)` in packet order.
type SpeedModifiers12 = Vec<(u128, f64, u8)>;

/// The movement attributes the server sent for a living mount (`entity_update_attributes`).
#[derive(Debug, Clone, Default)]
struct MountAttrs12 {
    id: i32,
    /// Movement speed: base and modifiers `(uuid, amount, operation)`.
    speed: Option<(f64, SpeedModifiers12)>,
    /// Jump strength base (`horse.jumpStrength`).
    jump: Option<f64>,
}

/// The living mount kind of a tracked 1.12 entity (its mob id), if it is one.
fn mount_kind_12(t: ghast_entity::EntityType) -> Option<ghast_physics::v1_12::MountKind> {
    use ghast_physics::v1_12::MountKind as K;
    let ghast_entity::EntityType::LegacyMob(m) = t else {
        return None;
    };
    Some(match m {
        100 => K::Horse,
        31 => K::Donkey,
        32 => K::Mule,
        28 => K::SkeletonHorse,
        29 => K::ZombieHorse,
        103 => K::Llama,
        90 => K::Pig,
        _ => return None,
    })
}

/// The attributes the server sent, applied to the mount.
fn apply_mount_attrs(m: &mut ghast_physics::v1_12::Mount, a: &MountAttrs12) {
    if let Some((base, mods)) = &a.speed {
        m.apply_speed_attribute(*base, mods);
    }
    if let Some(j) = a.jump {
        m.apply_jump_strength(j);
    }
}

/// 1.12 item id of the carrot on a stick.
const CARROT_ON_A_STICK_12: i32 = 398;
/// Capacity of [`Sim12::mount_attrs`] (the oldest entry goes first).
const MOUNT_ATTRS_CAP: usize = 64;

/// What the 1.12.2 glide reads beyond the physics state, decoded once an elytra was seen in the
/// chest slot: our shared flags (the server starts and ends the glide) and the rockets attached
/// to us.
#[derive(Debug, Default)]
struct Glide12 {
    /// Our entity data, rocket spawns and entity removals are read.
    watch: bool,
    /// The packet filter must change ([`Sim::take_filter_dirty`]).
    filter_dirty: bool,
    /// Our entity id (the tick's).
    own_id: i32,
    /// Firework rockets spawned but not (yet) known as attached to us: id, spawn height.
    pending: Vec<(i32, f64)>,
    /// The rockets attached to us, in the client world's entity list order (they tick after
    /// us): id, height (the spawn height, then ours after each of its ticks).
    rockets: Vec<(i32, f64)>,
}

/// The 1.12.2 spawn-object type of a firework rocket.
const FIREWORK_ROCKET_12: i8 = 76;

impl std::fmt::Debug for Sim12 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sim12")
            .field("world", &self.world)
            .field("pos", &self.player.pos)
            .finish_non_exhaustive()
    }
}

/// The dimension a 1.12.2 login (`login_id`) or respawn packet names.
fn dimension_of(raw: Option<&RawPacket>, login_id: i32) -> Option<i32> {
    let raw = raw?;
    // login: entity id (int), game mode (byte), dimension (int); respawn: dimension first
    let at = if raw.id == login_id { 5 } else { 0 };
    let b = raw.body.get(at..at + 4)?;
    Some(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

impl Sim12 {
    /// The dimension of the session's last join or respawn (`None`: none seen).
    fn dimension(&self) -> Option<i32> {
        dimension_of(
            self.session
                .respawn
                .as_ref()
                .or(self.session.login.as_ref()),
            ghast_protocol::v1_12_2::play::clientbound::id::LOGIN,
        )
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

    /// Test hook: sets one block.
    #[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    pub(crate) fn test_set_block(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        st: ghast_data::v1_12::BlockState,
    ) {
        self.world.set_block_state(x, y, z, st);
    }

    /// Test hook: the player state (from an oracle record).
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_set_player(&mut self, p: ghast_physics::v1_12::PlayerState) {
        self.player = p;
        self.piston_uncertain_at = None;
        // The oracle's player is in its chunk's entity list from the setup on.
        if let Some(n) = self.near.as_deref_mut()
            && p.added_to_chunk
        {
            n.list_seq += 1;
            n.me = Some((section_of(p.pos), n.list_seq));
        }
    }

    /// Test hook: the client position and box of a tracked entity that pushes or collides.
    #[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    pub(crate) fn test_near_box(&self, id: i32) -> Option<([f64; 3], ghast_physics::math::Aabb)> {
        let n = self.near.as_deref()?;
        let &k = n.index.get(&id)?;
        let c = &n.list[k as usize];
        Some((c.at, c.bb))
    }

    /// Test hook: the chunk store.
    #[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    pub(crate) fn test_world(&self) -> &ghast_world::v1_12::World {
        &self.world
    }

    /// Test hook: the player state.
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_player(&self) -> &ghast_physics::v1_12::PlayerState {
        &self.player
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
        self.glide.own_id = 1;
    }

    /// Test hook: the bits of our shared flags byte movement reads.
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    pub(crate) fn test_shared_flags_1_12(&self) -> u8 {
        self.ext.shared_flags(&self.player)
    }

    pub(crate) fn new() -> Self {
        Sim12 {
            world: ghast_world::v1_12::World::new(config()),
            player: fresh_player_1_12(),
            packets: ghast_physics::Packets::new(),
            force_step_position: ForceStepPosition::Off,
            entities: None,
            updates: BlockUpdates::default(),
            session: SessionPackets::default(),
            block_entities: false,
            near: None,
            profile_name: "".into(),
            entity_push: true,
            ext: ghast_physics::v1_12::PlayerExt::new(),
            glide: Box::default(),
            glide_on: false,
            rec: None,
            ride: None,
            left_boat: None,
            rider_jump: ghast_physics::v1_12::RiderJump::default(),
            mount_attrs: Vec::new(),
            carrot: false,
            reply: None,
            server_flags: None,
            living_flags: None,
            absorption: 0.0,
            absorption_dirty: false,
            maps: std::sync::atomic::AtomicI16::new(0),
            pistons: ghast_physics::v1_12::Pistons::new(),
            piston_edits: ghast_physics::v1_12::Edits::new(),
            piston_uncertain_at: None,
            piston_time: 0,
            piston_carry: Vec::new(),
        }
    }

    /// `block_action`: a piston's extend / retract runs the client's piston (the 1.12 client
    /// lets the block at the position handle it).
    fn block_action(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        let p: cb::BlockAction = raw.decode_as()?;
        self.piston_edits.clear();
        self.pistons.block_event(
            &self.world,
            [p.location.x, p.location.y, p.location.z],
            (p.block_id & 4095) as u8,
            p.byte1,
            p.byte2,
            &mut self.piston_edits,
        );
        self.apply_piston_edits();
        Ok(())
    }

    /// The player's tick while blocks move (kept out of the plain tick's code): the extended
    /// tick's state and the entity boxes it collides with, then the moving blocks. Entity pushes
    /// and rocket boosts are not applied in these ticks.
    #[cold]
    #[inline(never)]
    fn step_pistons(&mut self, pose: &Pose, controls: Controls, using_item: bool) {
        if let Some(r) = &mut self.rec {
            r.note_once("moving pistons not representable");
        }
        let input = ghast_physics::TickInput {
            keys: keys(controls),
            yaw: pose.yaw,
            pitch: pose.pitch,
            using_item,
        };
        let solids: &[ghast_physics::math::Aabb] =
            match (self.near.as_deref_mut(), self.entities.as_ref()) {
                (Some(n), Some(t)) if !n.idle() => {
                    n.solids(t, &self.world, &self.player);
                    &n.solids
                }
                _ => &[],
            };
        // The player's half: the moving blocks tick after every entity
        // ([`Sim12::tick_piston_phase`], from `tick_entities`).
        ghast_physics::v1_12::tick_player_among_pistons(
            &mut self.player,
            &mut self.ext,
            &input,
            &self.world,
            &ghast_physics::v1_12::Options::default(),
            solids,
            &self.pistons,
            &mut self.packets,
        );
    }

    /// The block-entity half of the client tick (`World.tickEntities` after every entity): the
    /// moving blocks advance and push the player and the other entities the client follows
    /// (it moves its copies itself; they interpolate on toward the server's positions), whose
    /// piston moves collide with the solid entities as they are at that moment.
    #[cold]
    #[inline(never)]
    fn tick_piston_phase(&mut self, pose: &mut Pose) {
        use ghast_physics::v1_12 as phys;
        if self.ride.is_some() {
            self.tick_piston_blocks();
            return;
        }
        // (search order, where it is kept, entity)
        type Other = ((i32, i32, i32, u64, u8), Kept, phys::PistonEntity);
        let mut others: Vec<Other> = Vec::new();
        let mut ghosts: Vec<ghast_physics::math::Aabb> = Vec::new();
        let mut player_key = None;
        let mut unmodelled = false;
        if let (Some(n), Some(t)) = (self.near.as_deref(), self.entities.as_ref()) {
            // The destroyed boats still in their chunks' lists.
            ghosts.extend(n.ghosts.iter().filter(|g| !g.cart).map(|g| g.bb));
            player_key = n.me.map(|(s, q)| (s[0], s[2], s[1], q, 0));
            for (k, c) in n.list.iter().enumerate() {
                let Some(e) = t.get(c.id) else { continue };
                if !Near12::present(t, &self.world, c) {
                    // Riders and carriers are not followed here.
                    unmodelled |= e.vehicle().is_some() && self.pistons.touches(&c.bb);
                    continue;
                }
                let name = match c.class {
                    Class12::Player => "player",
                    Class12::Boat => "boat",
                    Class12::Cart => "minecart",
                    _ => match e.entity_type() {
                        t @ ghast_entity::EntityType::LegacyMob(_) => {
                            ghast_entity::v1_12::info(t).map_or("", |i| i.name)
                        }
                        _ => "",
                    },
                };
                let living = !matches!(c.class, Class12::Boat | Class12::Cart);
                let alive = ghast_entity::v1_12::health(e).is_none_or(|h| h > 0.0);
                let spectator = c.class == Class12::Player && t.tab_game_mode(&e.uuid()) == Some(3);
                let pe = phys::PistonEntity {
                    bb: c.bb,
                    pos: c.at,
                    on_ground: c.on_ground,
                    in_web: c.in_web,
                    step_height: phys::step_height(name, living),
                    moved: !spectator,
                    collidable: matches!(c.class, Class12::Boat)
                        || (c.class == Class12::Shulker && alive),
                    pushable: !spectator
                        && phys::blocks_boat(
                            name,
                            living,
                            alive,
                            phys::entity_climbing(&self.world, c.at, c.bb.min_y),
                            !e.passengers().is_empty(),
                        ),
                    hits_pushable: phys::hits_pushable(name),
                    section: c.section,
                    carry: c.carry,
                };
                others.push((
                    (c.section[0], c.section[2], c.section[1], c.list_seq, 0),
                    Kept::Near(k),
                    pe,
                ));
            }
            // The entities a piston moves on the client that the near-entity model does not
            // hold: armor stands and bats (players, mobs, boats, minecarts and shulkers are
            // there); the solid objects it moves too (TNT, end crystals, falling blocks,
            // fireballs) are not followed.
            for e in t.iter() {
                use ghast_entity::EntityType as T;
                let name = match e.entity_type() {
                    T::LegacyObject(78) => "armor_stand",
                    ty @ T::LegacyMob(_)
                        if ghast_entity::v1_12::info(ty).is_some_and(|i| i.name == "bat") =>
                    {
                        "bat"
                    }
                    T::LegacyObject(50 | 51 | 63 | 70) => {
                        if let Some(b) = e.drawn_bounding_box() {
                            let bb =
                                ghast_physics::math::Aabb::new(b[0], b[1], b[2], b[3], b[4], b[5]);
                            unmodelled |= self.pistons.touches(&bb);
                        }
                        continue;
                    }
                    _ => continue,
                };
                let (Some(b), Some(o)) = (e.drawn_bounding_box(), e.search_order()) else {
                    continue;
                };
                let bb = ghast_physics::math::Aabb::new(b[0], b[1], b[2], b[3], b[4], b[5]);
                if e.vehicle().is_some() || !e.passengers().is_empty() {
                    unmodelled |= self.pistons.touches(&bb);
                    continue;
                }
                let section = [o.0, o.2, o.1];
                // Its place in its section's list among the near-entity model's entries: after
                // those that entered the list before it.
                let after = n
                    .list
                    .iter()
                    .filter(|c| {
                        c.section == section
                            && t.get(c.id)
                                .and_then(ghast_entity::Entity::search_order)
                                .is_some_and(|q| q.3 < o.3)
                    })
                    .map(|c| c.list_seq)
                    .max()
                    .unwrap_or(0);
                let carry = self
                    .piston_carry
                    .iter()
                    .find(|c| c.0 == e.id())
                    .map_or_else(Default::default, |c| c.1);
                let pe = phys::PistonEntity {
                    bb,
                    pos: e.drawn_position(),
                    on_ground: e.drawn_on_ground(),
                    in_web: e.drawn_in_web(),
                    step_height: phys::step_height(name, true),
                    moved: true,
                    collidable: false,
                    pushable: false,
                    hits_pushable: false,
                    section,
                    carry,
                };
                others.push((
                    (section[0], section[2], section[1], after, 1),
                    Kept::Extra(e.id()),
                    pe,
                ));
            }
        }
        others.sort_by_key(|c| c.0);
        let rank = player_key.map_or(others.len(), |o| others.iter().filter(|c| c.0 < o).count());
        let mut list: Vec<phys::PistonEntity> = others.iter().map(|c| c.2).collect();
        let f = |v: f64| (v.floor() as i32) >> 4;
        let p = self.player.pos;
        let place = phys::PlayerPlace {
            rank,
            section: [f(p[0]), f(p[1]).clamp(0, 15), f(p[2])],
        };
        self.piston_edits.clear();
        self.pistons.tick_after_entities_among(
            &mut self.player,
            &mut self.ext,
            &self.world,
            &ghosts,
            &mut list,
            place,
            self.piston_time,
            &mut self.piston_edits,
        );
        self.apply_piston_edits();
        // The client's own moves of its entity copies, which the crosshair picks there too.
        if let Some(n) = self.near.as_deref_mut() {
            for ((_, kept, before), after) in others.iter().zip(&list) {
                let k = match *kept {
                    Kept::Near(k) => k,
                    Kept::Extra(id) => {
                        if after.carry != before.carry {
                            match self.piston_carry.iter_mut().find(|c| c.0 == id) {
                                Some(c) => c.1 = after.carry,
                                None => self.piston_carry.push((id, after.carry)),
                            }
                        }
                        if after != before
                            && let Some(t) = self.entities.as_mut()
                        {
                            let b = after.bb;
                            t.client_pushed(
                                id,
                                after.pos,
                                [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
                                after.on_ground,
                                after.in_web,
                            );
                        }
                        continue;
                    }
                };
                let c = &mut n.list[k];
                c.on_ground = after.on_ground;
                c.in_web = after.in_web;
                c.carry = after.carry;
                if after.bb != before.bb || after.pos != before.pos {
                    c.bb = after.bb;
                    c.at = after.pos;
                    if c.class == Class12::Shulker && c.attached {
                        // Its tick puts it back on its attached block.
                        c.pushed = true;
                    } else {
                        c.pos = after.pos;
                    }
                }
                if (after.bb != before.bb
                    || after.pos != before.pos
                    || after.on_ground != before.on_ground
                    || after.in_web != before.in_web)
                    && let Some(t) = self.entities.as_mut()
                {
                    let b = after.bb;
                    t.client_pushed(
                        c.id,
                        after.pos,
                        [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
                        after.on_ground,
                        after.in_web,
                    );
                }
            }
        }
        if unmodelled {
            self.piston_uncertain_at = Some(self.player.ticks_alive);
        }
        sync_pose_12(pose, &self.player);
    }

    /// The moving blocks' tick while the player rides (they do not push it here).
    #[cold]
    #[inline(never)]
    fn tick_piston_blocks(&mut self) {
        self.piston_edits.clear();
        self.pistons
            .tick_blocks(&self.world, self.piston_time, &mut self.piston_edits);
        self.apply_piston_edits();
    }

    /// Writes the pistons' world changes into the chunk store.
    fn apply_piston_edits(&mut self) {
        for &([x, y, z], s) in &self.piston_edits {
            if self.world.set_block_state(x, y, z, s) {
                self.updates
                    .push(BlockPos::new(x, y, z), u32::from(s.raw()));
            }
        }
    }

    /// After a packet changed blocks: a moving block whose block is no longer a moving-piston
    /// block is gone.
    #[inline]
    fn prune_pistons(&mut self) {
        if !self.pistons.is_empty() {
            self.prune_pistons_slow();
        }
    }

    #[cold]
    #[inline(never)]
    fn prune_pistons_slow(&mut self) {
        let w = &self.world;
        self.pistons.retain(|m| {
            w.block_state(m.pos[0], m.pos[1], m.pos[2])
                .is_some_and(|s| s.block().id() == ghast_physics::v1_12::MOVING_PISTON)
        });
    }

    /// A sim with options (Grim compatibility, entities, world contents, movement recording).
    pub(crate) fn with(opts: &SimOptions) -> Self {
        let mut s = Self::new();
        s.force_step_position = opts.force_step_position;
        s.entities = opts.entities.map(ghast_entity::v1_12::Tracker::new);
        s.near = s.entities.is_some().then(Box::default);
        if let Some(n) = &opts.profile_name {
            s.profile_name = n.as_str().into();
        }
        if let Some(c) = opts.world {
            s.world = ghast_world::v1_12::World::new(c);
            s.block_entities = c.block_entities;
        }
        if opts.shared_chunks.is_some() {
            log::debug!("shared chunks are not used on 1.12.2; every section stays owned");
        }
        if let Some(p) = opts.record.as_deref() {
            match crate::record::Recorder::create(p) {
                Ok(r) => s.rec = Some(r),
                Err(e) => log::warn!("cannot record to {}: {e}", p.display()),
            }
        }
        s
    }
}

impl Sim12 {
    /// Recomputes [`Sim12::glide_on`].
    fn update_glide(&mut self) {
        self.glide_on = !self.ext.is_inert() || !self.glide.rockets.is_empty();
    }

    /// The tick with the extension state (gliding, rockets): out of line, so the plain tick
    /// stays as it was.
    #[cold]
    #[inline(never)]
    fn step_ext(&mut self, pose: &Pose, controls: Controls, using_item: bool) {
        let input = ghast_physics::TickInput {
            keys: keys(controls),
            yaw: pose.yaw,
            pitch: pose.pitch,
            using_item,
        };
        let solids: &[ghast_physics::math::Aabb] =
            match (self.near.as_deref_mut(), self.entities.as_ref()) {
                (Some(n), Some(t)) if !n.idle() => {
                    n.solids(t, &self.world, &self.player);
                    &n.solids
                }
                _ => &[],
            };
        ghast_physics::v1_12::tick_ext(
            &mut self.player,
            &mut self.ext,
            &input,
            &self.world,
            &ghast_physics::v1_12::Options::default(),
            solids,
            &mut self.packets,
        );
    }

    /// The attached rockets' ticks after ours (in the world's entity list after the entities
    /// spawned before them; the pushes of other entities come first here).
    #[cold]
    #[inline(never)]
    fn tick_rockets(&mut self, pose: &mut Pose) {
        for r in &mut self.glide.rockets {
            ghast_physics::v1_12::rocket_boost(&mut self.player, &self.ext);
            // Entity.baseTick: below y = -64 the rocket is removed, after this tick.
            if r.1 < -64.0 {
                r.0 = i32::MIN;
            }
            r.1 = self.player.pos[1];
        }
        self.glide.rockets.retain(|r| r.0 != i32::MIN);
        self.update_glide();
        let p = &self.player;
        pose.motion = Vec3::new(p.vel[0], p.vel[1], p.vel[2]);
    }

    /// A rocket spawn, removal or entity data, or our own entity data: decoded only when it
    /// can concern us.
    #[cold]
    #[inline(never)]
    fn glide_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::defs::p340::types::EntityMetadataValue as V;
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        let g = &mut self.glide;
        match raw.id {
            cb::id::SPAWN_ENTITY => {
                let p: cb::SpawnEntity = raw.decode_as()?;
                g.pending.retain(|r| r.0 != p.entity_id);
                g.rockets.retain(|r| r.0 != p.entity_id);
                if p.r#type == FIREWORK_ROCKET_12 {
                    if g.pending.len() >= 32 {
                        g.pending.remove(0);
                    }
                    g.pending.push((p.entity_id, p.y));
                }
            }
            cb::id::ENTITY_DESTROY => {
                let p: cb::EntityDestroy = raw.decode_as()?;
                for id in &p.entity_ids {
                    g.pending.retain(|r| r.0 != *id);
                    g.rockets.retain(|r| r.0 != *id);
                }
            }
            cb::id::ENTITY_METADATA => {
                let mut r = ghast_protocol::Reader::new(&raw.body);
                let id = r.read_varint()?;
                let own = id == g.own_id;
                let pending = g.pending.iter().position(|r| r.0 == id);
                if !own && pending.is_none() {
                    return Ok(());
                }
                let p: cb::EntityMetadata = raw.decode_as()?;
                for e in &p.metadata {
                    match (e.key, &e.value) {
                        // The shared flags: sprinting, fall flying (sneaking is the input's:
                        // `ClientPlayerEntity.isSneaking`).
                        (0, V::Byte(b)) if own => {
                            self.server_flags = Some(*b as u8);
                            self.ext.apply_shared_flags(&mut self.player, *b as u8);
                            if let Some(r) = &mut self.rec {
                                r.note("own entity flags not representable");
                            }
                        }
                        // LivingEntity's hand flags: the server's view of our item use.
                        (6, V::Byte(b)) if own => self.living_flags = Some(*b as u8),
                        // PlayerEntity's absorption amount (its first entry: 11).
                        (11, V::Float(a)) if own => {
                            self.absorption = *a;
                            self.absorption_dirty = true;
                        }
                        // A rocket's shooter (an entity id, 0 for none).
                        (7, V::VarInt(v)) if !own => {
                            if let Some(k) = pending {
                                let (rid, y) = g.pending.remove(k);
                                if *v == g.own_id {
                                    g.rockets.push((rid, y));
                                    log::debug!("firework rocket {rid} attached to us");
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        self.update_glide();
        Ok(())
    }

    /// The player's tick next to tracked entities: with the boxes of the boats and shulkers
    /// around it. Out of line, so the tick without entities stays the plain one.
    #[cold]
    #[inline(never)]
    fn step_near(&mut self, pose: &Pose, controls: Controls, using_item: bool) {
        let input = ghast_physics::TickInput {
            keys: keys(controls),
            yaw: pose.yaw,
            pitch: pose.pitch,
            using_item,
        };
        let (Some(n), Some(t)) = (self.near.as_deref_mut(), self.entities.as_ref()) else {
            return;
        };
        n.solids(t, &self.world, &self.player);
        ghast_physics::v1_12::tick_in(
            &mut self.player,
            &input,
            &self.world,
            &ghast_physics::v1_12::Options::default(),
            &n.solids,
            &mut self.packets,
        );
    }

    /// A tick in the boat we control (`ghast_physics::v1_12::tick_boat`), at the boat's place
    /// in the client world's entity list: the tracked entities before it step first (their
    /// interpolation, the lily pads their boats break), then the boat collides with the
    /// entities around it as they are then and the passenger with the boats and shulkers.
    /// Their pushes on the passenger are not applied (its motion is zeroed before its next
    /// tick, they change no packet).
    #[cold]
    #[inline(never)]
    fn step_ride(&mut self, pose: &Pose, controls: Controls) {
        let Some(r) = self.ride.as_deref_mut() else {
            return;
        };
        let id = r.id;
        let Seat12::Boat(boat) = &mut r.seat else {
            return;
        };
        let input = ghast_physics::TickInput {
            keys: keys(controls),
            yaw: pose.yaw,
            pitch: pose.pitch,
            // The passenger tick has no item slowdown.
            using_item: false,
        };
        let (solids, boat_solids): (&[_], &[_]) =
            match (self.near.as_deref_mut(), self.entities.as_ref()) {
                (Some(n), Some(t)) => {
                    if let Some(&k) = n.index.get(&id) {
                        let seq = n.list[k as usize].seq;
                        n.tick(t, &self.world, &self.player.bb, false, "", 0..seq);
                        for &[x, y, z] in &n.lily_pads {
                            self.world
                                .set_block_state(x, y, z, ghast_data::v1_12::BlockState::AIR);
                        }
                    }
                    n.solids(t, &self.world, &self.player);
                    // As far as the boat can move this tick (its velocity grows by at most
                    // the paddle and the flow push before the move).
                    let b = &*boat;
                    let reach = |v: f64| v.abs() + 3.0;
                    n.boat_solids(
                        t,
                        &self.world,
                        &b.bb,
                        [reach(b.vel[0]), reach(b.vel[1]), reach(b.vel[2])],
                    );
                    (&n.solids, &n.boat_solids)
                }
                _ => (&[], &[]),
            };
        let still = ghast_physics::v1_12::tick_boat(
            &mut self.player,
            &mut self.ext,
            boat,
            solids,
            boat_solids,
            &input,
            &self.world,
            &mut self.packets,
        );
        for &[x, y, z] in boat.broken_lily_pads() {
            self.world
                .set_block_state(x, y, z, ghast_data::v1_12::BlockState::AIR);
        }
        let (pos, bb) = (boat.pos, boat.bb);
        if let Some(n) = self.near.as_deref_mut()
            && let Some(c) = n.get_mut(id)
        {
            // The entry follows the client's boat (its interpolation stays where it was).
            c.follow(pos, bb);
        }
        if !still {
            log::debug!("boat {id} fell out of the world");
            self.leave_boat();
        }
    }

    /// A tick in the minecart we sit in (`ghast_physics::v1_12::tick_minecart`), at the cart's
    /// place in the client world's entity list (the entities before it step first).
    #[cold]
    #[inline(never)]
    fn step_cart(&mut self, pose: &Pose, controls: Controls) {
        let Some(r) = self.ride.as_deref_mut() else {
            return;
        };
        let id = r.id;
        let Seat12::Cart(cart) = &mut r.seat else {
            return;
        };
        let input = ghast_physics::TickInput {
            keys: keys(controls),
            yaw: pose.yaw,
            pitch: pose.pitch,
            // The passenger tick has no item slowdown.
            using_item: false,
        };
        let solids: &[_] = match (self.near.as_deref_mut(), self.entities.as_ref()) {
            (Some(n), Some(t)) => {
                if let Some(&k) = n.index.get(&id) {
                    let seq = n.list[k as usize].seq;
                    n.tick(t, &self.world, &self.player.bb, false, "", 0..seq);
                    for &[x, y, z] in &n.lily_pads {
                        self.world
                            .set_block_state(x, y, z, ghast_data::v1_12::BlockState::AIR);
                    }
                }
                n.solids(t, &self.world, &self.player);
                &n.solids
            }
            _ => &[],
        };
        ghast_physics::v1_12::tick_minecart(
            &mut self.player,
            &mut self.ext,
            cart,
            solids,
            &input,
            &self.world,
            &mut self.packets,
        );
        let (pos, bb) = (cart.pos, cart.bb);
        if let Some(n) = self.near.as_deref_mut()
            && let Some(c) = n.get_mut(id)
        {
            c.follow(pos, bb);
        }
    }

    /// The server's moves of the boat we ride (`onEntityPosition` / `onEntityUpdate`): the
    /// tracked position always, the interpolation while someone else drives it (the entity
    /// list follows our copy, see [`Near12::ridden`]).
    #[cold]
    #[inline(never)]
    fn boat_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        let Some(Ride12 {
            id,
            seat: Seat12::Boat(b),
        }) = self.ride.as_deref_mut()
        else {
            return Ok(());
        };
        let id = *id;
        match raw.id {
            cb::id::ENTITY_TELEPORT => {
                let p: cb::EntityTeleport = raw.decode_as()?;
                if p.entity_id == id {
                    b.server_teleport([p.x, p.y, p.z], p.yaw, p.pitch, p.on_ground);
                }
            }
            cb::id::REL_ENTITY_MOVE => {
                let p: cb::RelEntityMove = raw.decode_as()?;
                if p.entity_id == id {
                    b.server_update([p.d_x, p.d_y, p.d_z], None, p.on_ground);
                }
            }
            cb::id::ENTITY_MOVE_LOOK => {
                let p: cb::EntityMoveLook = raw.decode_as()?;
                if p.entity_id == id {
                    b.server_update([p.d_x, p.d_y, p.d_z], Some((p.yaw, p.pitch)), p.on_ground);
                }
            }
            cb::id::ENTITY_LOOK => {
                let p: cb::EntityLook = raw.decode_as()?;
                if p.entity_id == id {
                    b.server_update([0; 3], Some((p.yaw, p.pitch)), p.on_ground);
                }
            }
            cb::id::ENTITY => {
                let p: cb::Entity = raw.decode_as()?;
                if p.entity_id == id {
                    b.server_update([0; 3], None, false);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The server's moves of the minecart we sit in and its removal.
    #[cold]
    #[inline(never)]
    fn cart_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        let Some(Ride12 {
            id,
            seat: Seat12::Cart(c),
        }) = self.ride.as_deref_mut()
        else {
            return Ok(());
        };
        let id = *id;
        match raw.id {
            cb::id::ENTITY_TELEPORT => {
                let p: cb::EntityTeleport = raw.decode_as()?;
                if p.entity_id == id {
                    c.server_teleport([p.x, p.y, p.z], p.yaw, p.pitch);
                }
            }
            cb::id::REL_ENTITY_MOVE => {
                let p: cb::RelEntityMove = raw.decode_as()?;
                if p.entity_id == id {
                    c.server_update([p.d_x, p.d_y, p.d_z], None);
                }
            }
            cb::id::ENTITY_MOVE_LOOK => {
                let p: cb::EntityMoveLook = raw.decode_as()?;
                if p.entity_id == id {
                    c.server_update([p.d_x, p.d_y, p.d_z], Some((p.yaw, p.pitch)));
                }
            }
            cb::id::ENTITY_LOOK => {
                let p: cb::EntityLook = raw.decode_as()?;
                if p.entity_id == id {
                    c.server_update([0; 3], Some((p.yaw, p.pitch)));
                }
            }
            cb::id::ENTITY => {
                let p: cb::Entity = raw.decode_as()?;
                if p.entity_id == id {
                    c.server_update([0; 3], None);
                }
            }
            cb::id::ENTITY_DESTROY => {
                let p: cb::EntityDestroy = raw.decode_as()?;
                if p.entity_ids.contains(&id) {
                    log::debug!("minecart {id} destroyed");
                    self.leave_boat();
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// We ride a pig (it follows the carrot on a stick in our hands).
    #[inline]
    fn pig_ride(&self) -> bool {
        matches!(self.ride.as_deref(), Some(Ride12 { seat: Seat12::Mount(m), .. })
            if m.kind() == ghast_physics::v1_12::MountKind::Pig)
    }

    /// Our hands hold a carrot on a stick (or no longer do): a pig we ride is steered by it.
    fn set_carrot(&mut self, on: bool) {
        if self.carrot == on {
            return;
        }
        self.carrot = on;
        if let Some(t) = &mut self.entities {
            t.set_steer_carrot(on);
        }
        if let Some(Ride12 {
            seat: Seat12::Mount(m),
            ..
        }) = self.ride.as_deref_mut()
        {
            m.carrot = on;
        }
    }

    /// `entity_update_attributes` of a living mount: its movement speed and jump strength,
    /// kept for when we board it (and applied to the one we ride).
    #[cold]
    #[inline(never)]
    fn mount_attributes(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        let mut r = ghast_protocol::Reader::new(&raw.body);
        let id = r.read_varint()?;
        let Some(t) = self.entities.as_ref() else {
            return Ok(());
        };
        if t.get(id)
            .and_then(|e| mount_kind_12(e.entity_type()))
            .is_none()
        {
            return Ok(());
        }
        let p: cb::EntityUpdateAttributes = raw.decode_as()?;
        let k = match self.mount_attrs.iter().position(|a| a.id == id) {
            Some(k) => k,
            None => {
                if self.mount_attrs.len() >= MOUNT_ATTRS_CAP {
                    // Forget the mounts the tracker no longer knows, else the oldest.
                    self.mount_attrs.retain(|a| t.get(a.id).is_some());
                    if self.mount_attrs.len() >= MOUNT_ATTRS_CAP {
                        self.mount_attrs.remove(0);
                    }
                }
                self.mount_attrs.push(MountAttrs12 {
                    id,
                    ..MountAttrs12::default()
                });
                self.mount_attrs.len() - 1
            }
        };
        let a = &mut self.mount_attrs[k];
        for prop in &p.properties {
            let key: &str = &prop.key;
            if key.ends_with("generic.movementSpeed") {
                let mods = prop
                    .modifiers
                    .iter()
                    .map(|m| (m.uuid.as_u128(), m.amount, m.operation as u8))
                    .collect();
                a.speed = Some((prop.value, mods));
            } else if key == "horse.jumpStrength" {
                a.jump = Some(prop.value);
            }
        }
        let a = a.clone();
        if let Some(Ride12 {
            id: rid,
            seat: Seat12::Mount(m),
        }) = self.ride.as_deref_mut()
            && *rid == id
        {
            apply_mount_attrs(m, &a);
        }
        Ok(())
    }

    /// The living mount the server just seated us on, as the client has it: its client
    /// position (the server's when it is not followed), rotation, entity data and attributes.
    fn board_mount(&mut self, id: i32) -> Option<ghast_physics::v1_12::Mount> {
        use ghast_entity::MetaValue;
        let t = self.entities.as_ref()?;
        let e = t.get(id)?;
        let kind = mount_kind_12(e.entity_type())?;
        // What the client held while it watched the mob: its interpolation, velocity, body,
        // rearing, entity data.
        let shadow = self.near.as_deref_mut().and_then(|n| {
            let k = n.watched.iter().position(|w| w.0 == id)?;
            Some(n.watched.swap_remove(k).1)
        });
        if let Some(mut m) = shadow.filter(|m| m.kind() == kind) {
            m.board();
            if let Some(a) = self.mount_attrs.iter().find(|a| a.id == id) {
                apply_mount_attrs(&mut m, a);
            }
            m.carrot = self.carrot;
            return Some(m);
        }
        log::debug!("boarding {kind:?} {id} without its watched state (spawn not seen)");
        let pos = self
            .near
            .as_deref()
            .and_then(|n| n.index.get(&id).map(|&k| n.list[k as usize].pos))
            .unwrap_or(e.position());
        let mut m =
            ghast_physics::v1_12::Mount::new(kind, pos, e.yaw(), e.pitch(), e.head_yaw(), [0.0; 3]);
        m.set_tracked(e.position().map(|v| (v * 4096.0).floor() as i64));
        // The interpolation the client copy has pending (towards the server's rotation).
        if let Some(c) = self
            .near
            .as_deref()
            .and_then(|n| n.index.get(&id).map(|&k| &n.list[k as usize]))
            && c.steps > 0
        {
            m.set_interpolation(c.target, e.yaw(), e.pitch(), i32::from(c.steps));
        }
        let meta = e.metadata();
        if kind.horse_family() {
            // Without the metadata store (or before the server's entity data) a horse counts
            // as tame and saddled.
            use ghast_physics::v1_12::{HORSE_SADDLED, HORSE_TAME};
            let flags = meta.byte(13).map(|f| f as u8);
            if flags.is_none() {
                log::warn!(
                    "riding horse {id} without its entity data (the metadata store is off): \
                     its saddle / tame / rearing flags are unknown, taken as tame and saddled"
                );
            }
            m.apply_flags(flags.unwrap_or(HORSE_TAME | HORSE_SADDLED));
        } else {
            if let Some(MetaValue::Bool(b)) = meta.get(13) {
                m.apply_saddle(*b);
            }
            if let Some(MetaValue::VarInt(v)) = meta.get(14) {
                m.apply_boost(*v);
            }
        }
        if let Some(a) = self.mount_attrs.iter().find(|a| a.id == id) {
            apply_mount_attrs(&mut m, a);
        }
        m.carrot = self.carrot;
        Some(m)
    }

    /// The server's packets about the living mount we ride: its moves (followed only when the
    /// client does not move it), head yaw, entity data (horse status, pig saddle and boost) and
    /// its removal.
    #[cold]
    #[inline(never)]
    fn mount_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::defs::p340::types::EntityMetadataValue as V;
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        let Some(Ride12 {
            id,
            seat: Seat12::Mount(m),
        }) = self.ride.as_deref_mut()
        else {
            return Ok(());
        };
        let id = *id;
        let mut r = ghast_protocol::Reader::new(&raw.body);
        if raw.id != cb::id::ENTITY_DESTROY && r.read_varint()? != id {
            return Ok(());
        }
        match raw.id {
            cb::id::ENTITY_TELEPORT => {
                let p: cb::EntityTeleport = raw.decode_as()?;
                m.server_teleport([p.x, p.y, p.z], p.yaw, p.pitch, p.on_ground);
            }
            cb::id::REL_ENTITY_MOVE => {
                let p: cb::RelEntityMove = raw.decode_as()?;
                m.server_update([p.d_x, p.d_y, p.d_z], None, p.on_ground);
            }
            cb::id::ENTITY_MOVE_LOOK => {
                let p: cb::EntityMoveLook = raw.decode_as()?;
                m.server_update([p.d_x, p.d_y, p.d_z], Some((p.yaw, p.pitch)), p.on_ground);
            }
            cb::id::ENTITY_LOOK => {
                let p: cb::EntityLook = raw.decode_as()?;
                m.server_update([0; 3], Some((p.yaw, p.pitch)), p.on_ground);
            }
            cb::id::ENTITY => m.server_update([0; 3], None, false),
            cb::id::ENTITY_HEAD_ROTATION => {
                let p: cb::EntityHeadRotation = raw.decode_as()?;
                m.server_head_yaw(p.head_yaw);
            }
            cb::id::ENTITY_VELOCITY => {
                let p: cb::EntityVelocity = raw.decode_as()?;
                m.server_velocity(p.velocity.x, p.velocity.y, p.velocity.z);
            }
            cb::id::ENTITY_METADATA => {
                let p: cb::EntityMetadata = raw.decode_as()?;
                let horse = m.kind().horse_family();
                for e in &p.metadata {
                    match (e.key, &e.value) {
                        (13, V::Byte(b)) if horse => m.apply_flags(*b as u8),
                        (13, V::Boolean(b)) if !horse => m.apply_saddle(*b),
                        (14, V::VarInt(v)) if !horse => m.apply_boost(*v),
                        _ => {}
                    }
                }
            }
            cb::id::ENTITY_DESTROY => {
                let p: cb::EntityDestroy = raw.decode_as()?;
                if p.entity_ids.contains(&id) {
                    log::debug!("mount {id} destroyed");
                    self.leave_boat();
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A tick on the living mount we ride (`ghast_physics::v1_12::tick_mount`), at the mount's
    /// place in the client world's entity list: the tracked entities before it step first, then
    /// the mount and its passenger collide with the boats and shulkers around each.
    #[cold]
    #[inline(never)]
    fn step_mount(&mut self, pose: &Pose, controls: Controls) {
        let Some(r) = self.ride.as_deref_mut() else {
            return;
        };
        let id = r.id;
        let Seat12::Mount(m) = &mut r.seat else {
            return;
        };
        let input = ghast_physics::TickInput {
            keys: keys(controls),
            yaw: pose.yaw,
            pitch: pose.pitch,
            // The passenger tick has no item slowdown.
            using_item: false,
        };
        let mut mount_solids = Vec::new();
        let solids: &[_] = match (self.near.as_deref_mut(), self.entities.as_ref()) {
            (Some(n), Some(t)) => {
                if let Some(&k) = n.index.get(&id) {
                    let seq = n.list[k as usize].seq;
                    n.tick(t, &self.world, &self.player.bb, false, "", 0..seq);
                    for &[x, y, z] in &n.lily_pads {
                        self.world
                            .set_block_state(x, y, z, ghast_data::v1_12::BlockState::AIR);
                    }
                }
                n.solids(t, &self.world, m.body());
                mount_solids.extend_from_slice(&n.solids);
                n.solids(t, &self.world, &self.player);
                &n.solids
            }
            _ => &[],
        };
        ghast_physics::v1_12::tick_mount(
            &mut self.player,
            &mut self.ext,
            &mut self.rider_jump,
            m,
            solids,
            &mount_solids,
            &input,
            &self.world,
            &mut self.packets,
        );
        let (pos, bb) = (m.pos(), m.bb());
        if let Some(n) = self.near.as_deref_mut()
            && let Some(c) = n.get_mut(id)
        {
            // The entry follows the client's mount.
            c.follow(pos, bb);
        }
    }

    /// The player is off the boat it drove: the boat stays where it is on the client.
    fn leave_boat(&mut self) {
        // A boat keeps the interpolation it has pending (frozen while we drove it) and its
        // turn.
        if let Some(Ride12 {
            id,
            seat: Seat12::Boat(b),
        }) = self.ride.as_deref()
        {
            if let Some(n) = self.near.as_deref_mut()
                && let Some(c) = n.get_mut(*id)
            {
                c.target = b.interpolation_target();
                c.steps = b.interpolation_steps().clamp(0, 255) as u8;
            }
            let mut boat = b.clone();
            boat.leave();
            // Left between ticks (from inside one only when the boat fell out of the world).
            let tick = self.piston_time;
            self.left_boat = Some(Box::new(LeftBoat12 {
                id: *id,
                tick,
                boat,
            }));
        }
        // The mount keeps the interpolation its client copy had pending (also one frozen while
        // it was steered); the client watches it again from where it is.
        if let Some(Ride12 {
            id,
            seat: Seat12::Mount(m),
        }) = self.ride.as_deref()
            && let Some(n) = self.near.as_deref_mut()
        {
            if let Some(c) = n.get_mut(*id) {
                c.target = m.interpolation_target();
                c.steps = m.interpolation_steps().clamp(0, 255) as u8;
            }
            let mut m = (**m).clone();
            m.leave();
            n.watched.retain(|w| w.0 != *id);
            n.watched.push((*id, m));
        }
        self.ride = None;
        if let Some(n) = self.near.as_deref_mut() {
            n.ridden = None;
        }
    }

    /// Our entity id: the tracker's, else the join packet's.
    fn own_id(&self) -> i32 {
        self.entities
            .as_ref()
            .and_then(|t| t.self_id())
            .unwrap_or(self.glide.own_id)
    }

    /// `set_passengers` (boarding / leaving a boat) and `vehicle_move` (the server's correction
    /// of the boat we control: `onVehicleMove` applies it and answers with the boat's position at
    /// once).
    #[cold]
    #[inline(never)]
    fn vehicle_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        if raw.id == cb::id::VEHICLE_MOVE {
            if let Some(Ride12 {
                id: rid,
                seat: Seat12::Mount(m),
            }) = self.ride.as_deref_mut()
            {
                let rid = *rid;
                let p: cb::VehicleMove = raw.decode_as()?;
                // Only a mount the client moves takes the server's correction (and answers).
                if let Some(ghast_physics::Packet::MoveVehicle {
                    pos,
                    yaw,
                    pitch,
                    on_ground,
                }) = m.server_move([p.x, p.y, p.z], p.yaw, p.pitch)
                {
                    self.reply = Some(Outbound::VehicleMove {
                        pos: Vec3::new(pos[0], pos[1], pos[2]),
                        yaw,
                        pitch,
                        on_ground,
                    });
                    if let Some(r) = &mut self.rec {
                        r.vehicle_reply(pos, yaw, pitch, on_ground);
                    }
                    let (pos, bb) = (m.pos(), m.bb());
                    if let Some(n) = self.near.as_deref_mut()
                        && let Some(c) = n.get_mut(rid)
                    {
                        c.follow(pos, bb);
                    }
                }
                return Ok(());
            }
            if let Some(Ride12 {
                id: rid,
                seat: Seat12::Boat(boat),
            }) = self.ride.as_deref_mut()
                && boat.controlled()
            {
                let rid = *rid;
                let p: cb::VehicleMove = raw.decode_as()?;
                if let ghast_physics::Packet::MoveVehicle {
                    pos,
                    yaw,
                    pitch,
                    on_ground,
                } = boat.server_move([p.x, p.y, p.z], p.yaw, p.pitch)
                {
                    self.reply = Some(Outbound::VehicleMove {
                        pos: Vec3::new(pos[0], pos[1], pos[2]),
                        yaw,
                        pitch,
                        on_ground,
                    });
                }
                let (id, pos, bb) = (rid, boat.pos, boat.bb);
                if let Some(n) = self.near.as_deref_mut()
                    && let Some(c) = n.get_mut(id)
                {
                    c.follow(pos, bb);
                }
            }
            return Ok(());
        }
        let p: cb::SetPassengers = raw.decode_as()?;
        let me = self.own_id();
        let on = p.passengers.contains(&me);
        let seat = p.passengers.iter().position(|&v| v == me);
        let riding_it = self.ride.as_ref().is_some_and(|r| r.id == p.entity_id);
        if on
            && riding_it
            && let (
                Some(Ride12 {
                    seat: Seat12::Boat(b),
                    ..
                }),
                Some(i),
            ) = (self.ride.as_deref_mut(), seat)
        {
            // The passengers changed: our seat, and whether we still drive it.
            b.set_seat(i, p.passengers.len());
        }
        if on && !riding_it {
            // A minecart: at its client position (the server's when it is not followed), with
            // the server's position of it for the relative moves.
            let cart = self.entities.as_ref().and_then(|t| {
                let e = t.get(p.entity_id)?;
                if e.entity_type() != ghast_entity::EntityType::LegacyObject(10) {
                    return None;
                }
                let pos = self
                    .near
                    .as_deref()
                    .and_then(|n| n.index.get(&p.entity_id).map(|&k| n.list[k as usize].pos))
                    .unwrap_or(e.position());
                let mut c = ghast_physics::v1_12::Minecart::new(pos, e.yaw(), e.pitch());
                c.tracked = e.position().map(|v| (v * 4096.0).floor() as i64);
                Some(c)
            });
            if let Some(cart) = cart {
                log::debug!("in minecart {}", p.entity_id);
                self.ride = Some(Box::new(Ride12 {
                    id: p.entity_id,
                    seat: Seat12::Cart(cart),
                }));
                if let Some(n) = self.near.as_deref_mut() {
                    n.ridden = Some(p.entity_id);
                }
                return Ok(());
            }
            // A living mount: at its client position, with the rotation, entity data and
            // attributes the server last sent.
            if let Some(m) = self.board_mount(p.entity_id) {
                log::debug!(
                    "riding {:?} {} at {:?} (server {:?}, {} interpolation steps left), \
                     velocity {:?}, on ground {}",
                    m.kind(),
                    p.entity_id,
                    m.pos(),
                    m.tracked().map(|v| v as f64 / 4096.0),
                    m.interpolation_steps(),
                    m.vel(),
                    m.on_ground()
                );
                self.ride = Some(Box::new(Ride12 {
                    id: p.entity_id,
                    seat: Seat12::Mount(Box::new(m)),
                }));
                if let Some(n) = self.near.as_deref_mut() {
                    n.ridden = Some(p.entity_id);
                }
                return Ok(());
            }
            // startRiding a boat the client knows: at its client position and box, with the
            // rotation the server last sent, the interpolation the client copy has pending and
            // the turn of a boat we drove. Other vehicles are not simulated (the walking tick
            // goes on).
            let left = self.left_boat.take().filter(|l| l.id == p.entity_id);
            let now = self.piston_time;
            let boat = self.entities.as_ref().and_then(|t| {
                let e = t.get(p.entity_id)?;
                if e.entity_type() != ghast_entity::EntityType::LegacyObject(1) {
                    return None;
                }
                let mut b = match left {
                    // Left and boarded again with no tick between: as it was.
                    Some(l) if l.tick == now => l.boat,
                    _ => {
                        let c = self
                            .near
                            .as_deref()
                            .and_then(|n| n.index.get(&p.entity_id).map(|&k| &n.list[k as usize]));
                        let pos = c.map_or(e.position(), |c| c.pos);
                        let mut b = ghast_physics::v1_12::Boat::new(pos, e.yaw(), 0.0);
                        if let Some(c) = c {
                            b.bb = c.bb;
                        }
                        let (target, steps) = c.map_or((pos, 0), |c| (c.target, c.steps));
                        b.set_interpolation(
                            target,
                            e.yaw(),
                            e.pitch(),
                            i32::from(steps),
                            e.traced(),
                        );
                        if let Some(l) = left {
                            b.set_turn(l.boat.yaw_velocity(), l.boat.paddles());
                        }
                        b
                    }
                };
                b.set_seat(seat.unwrap_or(0), p.passengers.len());
                Some(b)
            });
            match boat {
                Some(boat) => {
                    log::debug!("riding boat {}", p.entity_id);
                    self.ride = Some(Box::new(Ride12 {
                        id: p.entity_id,
                        seat: Seat12::Boat(boat),
                    }));
                    if let Some(n) = self.near.as_deref_mut() {
                        n.ridden = Some(p.entity_id);
                    }
                }
                None => log::debug!(
                    "riding {} (not simulated: no entity tracking or not a boat)",
                    p.entity_id
                ),
            }
        } else if !on && riding_it {
            log::debug!("left boat {}", p.entity_id);
            self.leave_boat();
        }
        Ok(())
    }

    /// `World.tickEntities` after the player: the entities interpolate, the boats break lily
    /// pads, then they push the player. In a boat we control, only the entities after the boat
    /// in the entity list (the ones before it ticked before it, [`Sim12::step_ride`]).
    #[cold]
    #[inline(never)]
    fn tick_near(&mut self, pose: &mut Pose) {
        let (Some(n), Some(t)) = (self.near.as_deref_mut(), self.entities.as_ref()) else {
            return;
        };
        if !n.watched.is_empty() {
            let ridden = self.ride.as_ref().map(|r| r.id);
            tick_watched_mounts(n, t, &self.world, ridden);
        }
        // The destroyed boats have left their chunks' entity lists.
        n.ghosts.clear();
        if n.list.is_empty() {
            return;
        }
        let seqs = match n.ridden.and_then(|id| n.index.get(&id)) {
            Some(&k) => n.list[k as usize].seq + 1..u64::MAX,
            None => 0..u64::MAX,
        };
        let p = &mut self.player;
        // `updateEntityWithOptionalForce` of the player: a new chunk entity list after its tick.
        if p.added_to_chunk {
            let sec = section_of(p.pos);
            if n.me.is_none_or(|m| m.0 != sec) {
                n.list_seq += 1;
                n.me = Some((sec, n.list_seq));
            }
        }
        // Only a ticking player is in its chunk's entity list, where the pushers find it; the
        // bot riding a vehicle the client does not move or carrying something is not pushed
        // (not modelled). In the boat we control, the entities after the boat push the
        // passenger: its next tick in the boat zeroes that motion, a walking one (the server
        // took it off in between) starts with it.
        let riding_ours = n.ridden.is_some();
        let pushing = self.entity_push
            && p.added_to_chunk
            && !p.removed
            && !t.me().is_some_and(|m| {
                (m.vehicle().is_some() && !riding_ours) || !m.passengers().is_empty()
            });
        n.tick(t, &self.world, &p.bb, pushing, &self.profile_name, seqs);
        let mut changed = false;
        for k in 0..n.pushers.len() {
            let (seq, pusher) = n.pushers[k];
            if let Some(v) = ghast_physics::v1_12::push_by_with(p, &self.world, &pusher) {
                changed = true;
                if !n.watched.is_empty() {
                    watched_mount_pushed(n, seq, v);
                }
            }
        }
        if changed {
            pose.motion = Vec3::new(p.vel[0], p.vel[1], p.vel[2]);
            if let Some(r) = &mut self.rec {
                r.amend_state(&crate::record::state_1_12(p));
            }
        }
        // A boat's tick breaks the lily pads it touches in the client's world.
        for &[x, y, z] in &n.lily_pads {
            self.world
                .set_block_state(x, y, z, ghast_data::v1_12::BlockState::AIR);
        }
    }
}

/// 1.12.2 clientbound packets a recording reads ([`Sim12::record_vehicle_packet`]).
const RECORDED_VEHICLE_PACKETS_12: [i32; 13] = {
    use ghast_protocol::v1_12_2::play::clientbound::id;
    [
        id::SPAWN_ENTITY_LIVING,
        id::ENTITY_METADATA,
        id::ENTITY_UPDATE_ATTRIBUTES,
        id::ENTITY_VELOCITY,
        id::REL_ENTITY_MOVE,
        id::ENTITY_MOVE_LOOK,
        id::ENTITY_LOOK,
        id::ENTITY_TELEPORT,
        id::ENTITY_HEAD_ROTATION,
        id::ENTITY_EQUIPMENT,
        id::ENTITY_DESTROY,
        id::SET_PASSENGERS,
        id::VEHICLE_MOVE,
    ]
};

impl Sim12 {
    /// Recording: a clientbound packet of a living mount whose spawn the recording has (its
    /// minecraft-data name and wire body; the setup has our entity id), and the server's
    /// `vehicle_move` while we ride a mount; the oracle's `entity_packet` event handles the same
    /// bytes.
    #[cold]
    #[inline(never)]
    fn record_vehicle_packet(&mut self, raw: &RawPacket) {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        let Some(r) = self.rec.as_mut() else {
            return;
        };
        let name = match raw.id {
            cb::id::SPAWN_ENTITY_LIVING => "spawn_entity_living",
            cb::id::ENTITY_METADATA => "entity_metadata",
            cb::id::ENTITY_UPDATE_ATTRIBUTES => "entity_update_attributes",
            cb::id::ENTITY_VELOCITY => "entity_velocity",
            cb::id::REL_ENTITY_MOVE => "rel_entity_move",
            cb::id::ENTITY_MOVE_LOOK => "entity_move_look",
            cb::id::ENTITY_LOOK => "entity_look",
            cb::id::ENTITY_TELEPORT => "entity_teleport",
            cb::id::ENTITY_HEAD_ROTATION => "entity_head_rotation",
            cb::id::ENTITY_EQUIPMENT => "entity_equipment",
            cb::id::ENTITY_DESTROY => "entity_destroy",
            cb::id::SET_PASSENGERS => "set_passengers",
            cb::id::VEHICLE_MOVE => "vehicle_move",
            _ => return,
        };
        if raw.id == cb::id::VEHICLE_MOVE {
            if matches!(
                self.ride.as_deref(),
                Some(Ride12 {
                    seat: Seat12::Mount(_),
                    ..
                })
            ) {
                r.entity_packet(name, &raw.body);
            }
            return;
        }
        let spawns_mount = |_| {
            raw.decode_as::<cb::SpawnEntityLiving>()
                .ok()
                .and_then(|p| u8::try_from(p.r#type).ok())
                .and_then(|t| mount_kind_12(ghast_entity::EntityType::LegacyMob(t)))
                .is_some()
        };
        let spawn = raw.id == cb::id::SPAWN_ENTITY_LIVING;
        let Some(body) = crate::record::vehicle_packet_body(
            raw,
            cb::id::SET_PASSENGERS,
            cb::id::ENTITY_DESTROY,
            &mut r.vehicles,
            |id| spawn && spawns_mount(id),
        ) else {
            return;
        };
        r.entity_packet(name, &body);
    }

    /// Recording: the items in the hands when the inventory may have changed them (numeric
    /// item ids: what steers a pig).
    #[cold]
    #[inline(never)]
    fn record_hands(&mut self, inv: &mut ghast_inventory::Inventory) {
        let Some(r) = self.rec.as_mut() else {
            return;
        };
        if !inv.take_player_touched() && r.hands.is_some() {
            return;
        }
        let hands = [inv.held().map(|s| s.id()), inv.offhand().map(|s| s.id())];
        if r.hands == Some(hands) {
            return;
        }
        r.hands = Some(hands);
        let [main, off] = hands.map(|h| h.map(|i| i.to_string()));
        r.hands_legacy(main.as_deref(), off.as_deref());
    }
}

/// The server's packets about the living mounts the client watches (not the one we ride): a
/// mob spawn of a mount type starts watching it (its spawn position, angle bytes, velocity and
/// entity data); moves, looks, head yaw, velocity and entity data follow; a removal ends it.
#[cold]
#[inline(never)]
fn watched_packet(n: &mut Near12, ridden: Option<i32>, raw: &RawPacket) -> Result<(), SimError> {
    use ghast_entity::EntityType;
    use ghast_protocol::defs::p340::types::EntityMetadataValue as V;
    use ghast_protocol::v1_12_2::play::clientbound as cb;
    let horse_meta = |m: &mut ghast_physics::v1_12::Mount, list: &[_]| {
        let list: &[ghast_protocol::defs::p340::types::EntityMetadataEntry] = list;
        let horse = m.kind().horse_family();
        for e in list {
            match (e.key, &e.value) {
                (13, V::Byte(b)) if horse => m.apply_flags(*b as u8),
                (13, V::Boolean(b)) if !horse => m.apply_saddle(*b),
                (14, V::VarInt(v)) if !horse => m.apply_boost(*v),
                _ => {}
            }
        }
    };
    if raw.id == cb::id::ENTITY_DESTROY {
        let p: cb::EntityDestroy = raw.decode_as()?;
        n.watched.retain(|w| !p.entity_ids.contains(&w.0));
        return Ok(());
    }
    if raw.id == cb::id::SPAWN_ENTITY_LIVING {
        let p: cb::SpawnEntityLiving = raw.decode_as()?;
        n.watched.retain(|w| w.0 != p.entity_id);
        let Some(kind) = u8::try_from(p.r#type)
            .ok()
            .and_then(|t| mount_kind_12(EntityType::LegacyMob(t)))
        else {
            return Ok(());
        };
        // onMobSpawn: angles `byte * 360 / 256.0F`, velocity `raw / 8000.0F`.
        let deg = |b: i8| (i32::from(b) * 360) as f32 / 256.0;
        let v = p.velocity;
        let vel = [v.x, v.y, v.z].map(|c| f64::from(f32::from(c) / 8000.0));
        let mut m = ghast_physics::v1_12::Mount::watched(
            kind,
            [p.x, p.y, p.z],
            deg(p.yaw),
            deg(p.pitch),
            deg(p.head_pitch),
            vel,
        );
        horse_meta(&mut m, &p.metadata);
        n.watched.push((p.entity_id, m));
        return Ok(());
    }
    let id = ghast_protocol::Reader::new(&raw.body).read_varint()?;
    if ridden == Some(id) {
        return Ok(());
    }
    let Some((_, m)) = n.watched.iter_mut().find(|w| w.0 == id) else {
        return Ok(());
    };
    match raw.id {
        cb::id::ENTITY_TELEPORT => {
            let p: cb::EntityTeleport = raw.decode_as()?;
            log::trace!("watched mount {id}: teleport {:?}", [p.x, p.y, p.z]);
            m.server_teleport([p.x, p.y, p.z], p.yaw, p.pitch, p.on_ground);
        }
        cb::id::REL_ENTITY_MOVE => {
            let p: cb::RelEntityMove = raw.decode_as()?;
            m.server_update([p.d_x, p.d_y, p.d_z], None, p.on_ground);
        }
        cb::id::ENTITY_MOVE_LOOK => {
            let p: cb::EntityMoveLook = raw.decode_as()?;
            m.server_update([p.d_x, p.d_y, p.d_z], Some((p.yaw, p.pitch)), p.on_ground);
        }
        cb::id::ENTITY_LOOK => {
            let p: cb::EntityLook = raw.decode_as()?;
            m.server_update([0; 3], Some((p.yaw, p.pitch)), p.on_ground);
        }
        cb::id::ENTITY => m.server_update([0; 3], None, false),
        cb::id::ENTITY_HEAD_ROTATION => {
            let p: cb::EntityHeadRotation = raw.decode_as()?;
            m.server_head_yaw(p.head_yaw);
        }
        cb::id::ENTITY_VELOCITY => {
            let p: cb::EntityVelocity = raw.decode_as()?;
            log::trace!("watched mount {id}: velocity {:?}", p.velocity);
            m.server_velocity(p.velocity.x, p.velocity.y, p.velocity.z);
        }
        cb::id::ENTITY_METADATA => {
            let p: cb::EntityMetadata = raw.decode_as()?;
            horse_meta(m, &p.metadata);
        }
        _ => {}
    }
    Ok(())
}

/// One client tick of every living mount the client watches (`tick_watched`); one another
/// entity rides is no longer modelled.
#[cold]
#[inline(never)]
fn tick_watched_mounts(
    n: &mut Near12,
    t: &ghast_entity::v1_12::Tracker,
    w: &ghast_world::v1_12::World,
    ridden: Option<i32>,
) {
    let me = t.self_id();
    n.watched.retain(|(id, _)| {
        t.get(*id)
            .is_some_and(|e| e.vehicle().is_none() && e.passengers().iter().all(|&p| Some(p) == me))
    });
    for (id, m) in &mut n.watched {
        if ridden == Some(*id) {
            continue;
        }
        let [x, _, z] = m.pos();
        if !w.is_column_loaded((x.floor() as i32) >> 4, (z.floor() as i32) >> 4) {
            continue;
        }
        ghast_physics::v1_12::tick_watched(m, w);
    }
}

/// A watched mount that pushed the player (`key`: its sort key in the push list, its place in
/// the entity list × 4) takes the opposite push itself.
#[cold]
#[inline(never)]
fn watched_mount_pushed(n: &mut Near12, key: u64, player: [f64; 2]) {
    let Some(id) = n.list.iter().find(|c| c.seq * 4 == key).map(|c| c.id) else {
        return;
    };
    if let Some((_, m)) = n.watched.iter_mut().find(|w| w.0 == id) {
        m.pushed_player(player);
    }
}

/// A fresh 1.12 client player: not yet in a chunk (the first tick with its column loaded adds
/// it, the next one moves it), as vanilla.
fn fresh_player_1_12() -> ghast_physics::v1_12::PlayerState {
    let mut p = ghast_physics::v1_12::PlayerState::new([0.0; 3], 0.0, 0.0);
    p.added_to_chunk = false;
    p
}

impl WorldView for Sim12 {
    fn collisions(&self) -> (bool, bool) {
        (
            self.player.horizontal_collision,
            self.player.vertical_collision,
        )
    }

    fn piston_uncertain(&self) -> bool {
        self.piston_uncertain_at == Some(self.player.ticks_alive)
    }

    fn column(&self, chunk_x: i32, chunk_z: i32) -> Option<&ghast_world::Column> {
        self.world.column(chunk_x, chunk_z)
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.is_column_loaded(chunk_x, chunk_z)
    }

    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.world.block_state(x, y, z).map(|s| u32::from(s.raw()))
    }

    fn entities(&self) -> Option<&ghast_entity::Entities> {
        self.entities.as_deref()
    }

    fn loaded_columns(&self) -> usize {
        self.world.columns().len()
    }

    fn block_query(&self, x: i32, y: i32, z: i32) -> Option<BlockQuery> {
        let s = self.world.block_state(x, y, z)?;
        let b = s.block();
        let info = b.info();
        Some(BlockQuery {
            exact: Some(crate::hands::ExactDig::V1_12),
            air: b.material().kind == ghast_data::v1_12::MaterialKind::Air,
            water: matches!(b.id(), 8 | 9),
            block: u16::from(b.id()),
            hardness: info.hardness.unwrap_or(-1.0),
            dig_material: info.material,
            harvest_tools: info.harvest_tools,
            selection: ray_1_12(&self.world, x, y, z),
            stairs: None,
            activates: activates_1_12(b.id()),
        })
    }

    fn crosshair(
        &self,
        eyes: Vec3,
        (yaw, pitch): (f32, f32),
        _look: Vec3,
        reach: f64,
    ) -> Option<crate::BlockHit> {
        // The oracle-verified 1.12 pick (ghast_physics::pick::v1_12: vanilla's ray shapes,
        // Entity.rayTrace with the float look vector).
        use ghast_physics::pick::v1_12 as pick;
        let eye = [eyes.x, eyes.y, eyes.z];
        let hit = pick::pick(&self.world, eye, pick::look_vector(yaw, pitch), reach)?;
        block_hit(&hit, eye)
    }
}

impl Sim for Sim12 {
    fn crosshair_target(&self, q: &PickQuery<'_>) -> Crosshair {
        // The oracle-verified GameRenderer.updateTargetedEntity: block ray at the game
        // mode's reach, then the entity ray.
        use ghast_physics::pick::v1_12 as pick;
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
            use ghast_protocol::v1_12_2::play::clientbound::id;
            if raw.id == id::LOGIN
                || (raw.id == id::RESPAWN && dimension_of(Some(raw), id::LOGIN) != self.dimension())
            {
                // a new client world
                *self.maps.get_mut() = 0;
            }
            self.session.note(raw, id::LOGIN, id::RESPAWN);
            // Our entity data always (the shared flags); rocket spawns and removals while
            // gliding can happen.
            if raw.id == id::ENTITY_METADATA
                || (self.glide.watch && matches!(raw.id, id::SPAWN_ENTITY | id::ENTITY_DESTROY))
            {
                self.glide_packet(raw)?;
            }
        }
        if let Some(t) = &mut self.entities
            && t.wants(raw.id)
        {
            t.apply(raw)?;
            if let Some(n) = &mut self.near {
                n.packet(t, raw);
            }
        }
        if self.rec.is_some() {
            self.record_vehicle_packet(raw);
        }
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        if let Some(n) = self.near.as_deref_mut()
            && (raw.id == cb::id::SPAWN_ENTITY_LIVING
                || (!n.watched.is_empty()
                    && matches!(
                        raw.id,
                        cb::id::ENTITY_TELEPORT
                            | cb::id::REL_ENTITY_MOVE
                            | cb::id::ENTITY_MOVE_LOOK
                            | cb::id::ENTITY_LOOK
                            | cb::id::ENTITY
                            | cb::id::ENTITY_HEAD_ROTATION
                            | cb::id::ENTITY_VELOCITY
                            | cb::id::ENTITY_METADATA
                            | cb::id::ENTITY_DESTROY
                    )))
        {
            let ridden = self.ride.as_ref().map(|r| r.id);
            watched_packet(n, ridden, raw)?;
        }
        if matches!(raw.id, cb::id::SET_PASSENGERS | cb::id::VEHICLE_MOVE) {
            return self.vehicle_packet(raw);
        }
        if raw.id == cb::id::ENTITY_UPDATE_ATTRIBUTES {
            return self.mount_attributes(raw);
        }
        if matches!(
            self.ride.as_deref(),
            Some(Ride12 {
                seat: Seat12::Mount(_),
                ..
            })
        ) && matches!(
            raw.id,
            cb::id::ENTITY_TELEPORT
                | cb::id::REL_ENTITY_MOVE
                | cb::id::ENTITY_MOVE_LOOK
                | cb::id::ENTITY_LOOK
                | cb::id::ENTITY
                | cb::id::ENTITY_HEAD_ROTATION
                | cb::id::ENTITY_VELOCITY
                | cb::id::ENTITY_DESTROY
                | cb::id::ENTITY_METADATA
        ) {
            self.mount_packet(raw)?;
        }
        if matches!(
            raw.id,
            cb::id::ENTITY_TELEPORT
                | cb::id::REL_ENTITY_MOVE
                | cb::id::ENTITY_MOVE_LOOK
                | cb::id::ENTITY_LOOK
                | cb::id::ENTITY
        ) && matches!(
            self.ride.as_deref(),
            Some(Ride12 {
                seat: Seat12::Boat(_),
                ..
            })
        ) {
            self.boat_packet(raw)?;
        }
        if matches!(
            raw.id,
            cb::id::ENTITY_TELEPORT
                | cb::id::REL_ENTITY_MOVE
                | cb::id::ENTITY_MOVE_LOOK
                | cb::id::ENTITY_LOOK
                | cb::id::ENTITY
                | cb::id::ENTITY_DESTROY
        ) && matches!(
            self.ride.as_deref(),
            Some(Ride12 {
                seat: Seat12::Cart(_),
                ..
            })
        ) {
            self.cart_packet(raw)?;
        }
        if raw.id == cb::id::TEAMS {
            if let Some(n) = &mut self.near
                && !n
                    .teams
                    .apply(&raw.body, super::teams::TeamLayout::Legacy1_12)
            {
                log::debug!("bad teams packet ({} B)", raw.body.len());
            }
            return Ok(());
        }
        if let Some(n) = &mut self.near
            && matches!(
                raw.id,
                cb::id::MAP_CHUNK
                    | cb::id::BLOCK_CHANGE
                    | cb::id::MULTI_BLOCK_CHANGE
                    | cb::id::LOGIN
                    | cb::id::RESPAWN
            )
        {
            n.world_version = n.world_version.wrapping_add(1);
        }
        let w = &mut self.world;
        match raw.id {
            cb::id::UPDATE_TIME => {
                // The client world's time (world age), which the piston move limit compares.
                let p: cb::UpdateTime = raw.decode_as()?;
                self.piston_time = p.age;
            }
            cb::id::LOGIN => {
                self.ride = None;
                self.mount_attrs.clear();
                self.pistons.clear();
                self.piston_time = 0;
                let p: cb::Login = raw.decode_as()?;
                // Our entity id (our entity data names us by it).
                self.glide.own_id = p.entity_id;
                w.apply_login(&p);
            }
            cb::id::RESPAWN => {
                self.ride = None;
                self.mount_attrs.clear();
                self.pistons.clear();
                w.apply_respawn(&raw.decode_as()?);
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
            cb::id::BLOCK_CHANGE => {
                let p: cb::BlockChange = raw.decode_as()?;
                self.updates.push(p.location, p.r#type as u32);
                w.apply_block_change(&p);
                self.prune_pistons();
            }
            cb::id::BLOCK_ACTION => return self.block_action(raw),
            cb::id::MULTI_BLOCK_CHANGE => {
                let p: cb::MultiBlockChange = raw.decode_as()?;
                for r in &p.records {
                    let x = p.chunk_x * 16 + i32::from(r.horizontal_pos >> 4);
                    let z = p.chunk_z * 16 + i32::from(r.horizontal_pos & 15);
                    self.updates
                        .push(BlockPos::new(x, i32::from(r.y), z), r.block_id as u32);
                }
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
            cb::id::TILE_ENTITY_DATA if self.block_entities => {
                w.apply_tile_entity_data(&raw.decode_as()?);
            }
            _ => {}
        }
        Ok(())
    }

    fn reset_player(&mut self) {
        let abilities = self.player.abilities;
        let food = self.player.food_level;
        self.player = fresh_player_1_12();
        self.piston_uncertain_at = None;
        self.pistons.reset_player();
        self.player.abilities = abilities;
        self.player.food_level = food;
        // A new client player: not gliding, no rockets, not riding, an empty jump bar.
        self.leave_boat();
        self.rider_jump = ghast_physics::v1_12::RiderJump::default();
        self.ext.fall_flying = false;
        self.glide.rockets.clear();
        self.glide.pending.clear();
        self.update_glide();
        self.server_flags = None;
        self.absorption_dirty |= self.absorption != 0.0;
        self.absorption = 0.0;
    }

    fn teleport(&mut self, pose: &mut Pose, t: &Teleport) {
        // The engine keeps the look (its rotation may have moved it since the last tick).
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
        sync_pose_12(pose, &self.player);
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

    fn status_effects(&mut self, effects: &std::collections::BTreeMap<i8, i8>) {
        if let Some(r) = &mut self.rec {
            r.effects(effects);
        }
        let e = &mut self.player.effects;
        e.jump_boost = effects.get(&8).map(|a| i32::from(*a));
        e.blindness = effects.contains_key(&15);
        e.levitation = effects.get(&25).map(|a| i32::from(*a));
    }

    fn boots(&mut self, depth_strider: u8, _soul_speed: u8) {
        // Soul speed does not exist in 1.12.
        self.player.depth_strider = depth_strider;
    }

    fn spectator(&mut self, on: bool) {
        self.player.spectator = on;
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

    fn world_packet_ids(&self) -> Vec<i32> {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        let mut ids: Vec<i32> = self.world.packet_ids().collect();
        // Riding: boarding and the server's boat corrections. Our entity data: the shared
        // flags (sprinting, fall flying).
        ids.extend([
            cb::id::SET_PASSENGERS,
            cb::id::VEHICLE_MOVE,
            cb::id::ENTITY_METADATA,
            // The living mounts' movement speed and jump strength.
            cb::id::ENTITY_UPDATE_ATTRIBUTES,
            // Pistons: the client moves the blocks itself.
            cb::id::BLOCK_ACTION,
        ]);
        if self.glide.watch {
            // Gliding: the rockets the server attaches to us.
            ids.extend([cb::id::SPAWN_ENTITY, cb::id::ENTITY_DESTROY]);
        }
        // A recording: every packet of a living mount ([`Sim12::record_vehicle_packet`]).
        if self.rec.is_some() {
            ids.extend(RECORDED_VEHICLE_PACKETS_12);
        }
        ids
    }

    fn take_filter_dirty(&mut self) -> bool {
        std::mem::take(&mut self.glide.filter_dirty)
    }

    #[cfg(all(test, ghast_modern, feature = "v1_8", feature = "v1_16_5"))]
    fn test_set_own_id(&mut self, id: i32) {
        self.glide.own_id = id;
    }

    fn eye_height(&self) -> Option<f64> {
        // PlayerEntity.getEyeHeight: sneaking (or 1.65 high) 1.62 - 0.08, gliding (or 0.6
        // high) 0.4.
        let p = &self.player;
        let f: f32 = if p.sneaking() || p.height == 1.65 {
            1.62 - 0.08
        } else if self.ext.fall_flying || p.height == 0.6 {
            0.4
        } else {
            1.62
        };
        Some(f64::from(f))
    }

    fn attack_hurts(&self, e: &ghast_entity::Entity) -> bool {
        use ghast_entity::EntityType as T;
        // 1.12.2 `damage` on the client: `OtherClientPlayerEntity` always, boats and minecarts
        // (`world.isClient` → true), the end crystal, the ghast fireball (an attacker given),
        // the shulker bullet. LivingEntity is false on the client; paintings / item frames
        // are skipped by `handleAttack`; small / dragon fireballs and wither skulls are never
        // damaged.
        match e.entity_type() {
            T::Player => true,
            T::LegacyObject(t) => matches!(t, 1 | 10 | 51 | 63 | 67),
            _ => false,
        }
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

    fn server_flags(&self) -> Option<u8> {
        self.server_flags
    }

    #[inline]
    fn take_absorption(&mut self) -> Option<f32> {
        std::mem::take(&mut self.absorption_dirty).then_some(self.absorption)
    }

    #[inline]
    fn take_living_flags(&mut self) -> Option<u8> {
        self.living_flags.take()
    }

    fn velocity_now(&self) -> Vec3 {
        let v = self.player.vel;
        Vec3::new(v[0], v[1], v[2])
    }

    fn mount_rules(&self, entity_id: i32) -> Option<ghast_inventory::MountRules> {
        // HorseScreenHandler: the saddle slot asks canBeSaddled (every mount but llamas), the
        // armor slot isArmor (horse armor for horses, carpets for llamas): the type decides.
        use ghast_inventory::{MountArmor, MountRules};
        let e = self.entities.as_ref()?.get(entity_id)?;
        Some(match ghast_entity::v1_12::info(e.entity_type())?.name {
            "horse" => MountRules::new(true, MountArmor::HorseArmor),
            "donkey" | "mule" | "zombie_horse" | "skeleton_horse" => {
                MountRules::new(true, MountArmor::None)
            }
            "llama" => MountRules::new(false, MountArmor::Carpet),
            _ => return None,
        })
    }

    fn take_reply(&mut self) -> Option<Outbound> {
        self.reply.take()
    }

    fn vehicle(&self) -> Option<crate::common::Vehicle> {
        let r = self.ride.as_deref()?;
        let b = match &r.seat {
            Seat12::Boat(b) => b,
            Seat12::Mount(m) => {
                let p = m.pos();
                return Some(crate::common::Vehicle {
                    entity_id: r.id,
                    pos: Vec3::new(p[0], p[1], p[2]),
                    yaw: m.yaw(),
                    pitch: m.pitch(),
                    on_ground: m.on_ground(),
                    controlled: m.steered(),
                });
            }
            Seat12::Cart(c) => {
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

    #[inline(always)]
    fn modern_inputs(&self) -> bool {
        // The elytra is read on jump presses in the air (the request needs that); a pig we ride
        // reads the hands every tick.
        !self.player.on_ground || self.pig_ride()
    }

    fn pre_tick_wanted(&self) -> bool {
        self.pig_ride()
    }

    fn hand_items(&mut self, inv: &mut ghast_inventory::Inventory) {
        if self.rec.is_some() {
            self.record_hands(inv);
        }
    }

    fn hands_at_packet(&mut self, inv: &ghast_inventory::Inventory) {
        // PigEntity.canBeControlledByRider reads the hands whenever it is asked: by each move
        // packet of the pig too (`onEntityUpdate` / `onEntityPosition`).
        if self.pig_ride() {
            let carrot = |s: Option<&ghast_inventory::Stack>| {
                s.is_some_and(|s| s.id() == CARROT_ON_A_STICK_12)
            };
            self.set_carrot(carrot(inv.held()) || carrot(inv.offhand()));
        }
    }

    #[inline]
    fn pre_tick(&mut self, inv: &ghast_inventory::Inventory, t: &crate::sim::PreTick) -> bool {
        if self.pig_ride() {
            // PigEntity.canBeControlledByRider: a carrot on a stick in either hand.
            let carrot = |s: Option<&ghast_inventory::Stack>| {
                s.is_some_and(|s| s.id() == CARROT_ON_A_STICK_12)
            };
            self.set_carrot(carrot(inv.held()) || carrot(inv.offhand()));
        }
        if t.controls.jump {
            // ElytraItem.isUsable: damage below 431 (elytra, item 443).
            self.ext.elytra = inv.armor(1).is_some_and(|s| {
                s.id() == 443 && s.damage_value(ghast_inventory::Version::V1_12) < 432 - 1
            });
            if self.ext.elytra && !self.glide.watch {
                self.glide.watch = true;
                self.glide.filter_dirty = true;
            }
            self.update_glide();
        }
        true
    }

    fn gliding(&self) -> bool {
        self.ext.fall_flying
    }

    fn entity_config(&self) -> Option<ghast_entity::Config> {
        self.entities.as_ref().map(|t| t.config())
    }

    fn set_entities(&mut self, config: Option<ghast_entity::Config>) {
        if self.entity_config() == config {
            return;
        }
        self.entities = config.map(|c| {
            let mut t = ghast_entity::v1_12::Tracker::new(c);
            self.session.replay(|r| {
                if let Err(e) = t.apply(r) {
                    log::debug!("entity tracker: session packet 0x{:02x}: {e}", r.id);
                }
            });
            t
        });
        // The tracker starts empty (entities spawned before are known once the server resends
        // them), and teams sent before are not known (all pushes allowed).
        self.near = self.entities.is_some().then(Box::default);
    }

    fn entity_packet_ids(&self) -> Vec<i32> {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        self.entities
            .as_ref()
            .map(|t| t.packet_ids().chain([cb::id::TEAMS]).collect())
            .unwrap_or_default()
    }

    fn tick_entities(&mut self, pose: &mut Pose) {
        if self.near.is_some() {
            self.tick_near(pose);
        }
        if self.glide_on && !self.glide.rockets.is_empty() {
            self.tick_rockets(pose);
        }
        // The other entities' interpolation steps (what the next tick's pick sees).
        if let Some(t) = &mut self.entities {
            t.tick_client();
        }
        // The block entities tick last; then ClientWorld.tick advances the world time.
        if !self.pistons.is_empty() {
            self.tick_piston_phase(pose);
        }
        self.piston_time = self.piston_time.wrapping_add(1);
    }

    fn entities_mut(&mut self) -> Option<&mut ghast_entity::Entities> {
        self.entities.as_mut().map(|t| t.store_mut())
    }

    fn set_entity_push(&mut self, on: bool) {
        self.entity_push = on;
    }

    fn predict_air(&mut self, x: i32, y: i32, z: i32) {
        self.world
            .set_block_state(x, y, z, ghast_data::v1_12::BlockState::AIR);
    }

    fn place_rules(
        &self,
        q: &crate::sim::predict::PlaceQuery<'_>,
    ) -> crate::sim::predict::PlaceRules {
        crate::sim::place112::rules(&self.world, &self.player.bb, q)
    }

    fn air_use(&self, q: &crate::sim::predict::AirQuery<'_>) -> crate::sim::predict::AirAnswer {
        let p = &self.player;
        crate::sim::use112::air_use(
            &crate::sim::use112::Ctx {
                world: &self.world,
                bb: p.bb,
                climbing: ghast_physics::v1_12::is_climbing(p, &self.world),
                fall_flying: self.ext.fall_flying,
                nether: self.dimension() == Some(-1),
                entities: self.entities.as_deref(),
                own_id: self.own_id(),
                maps: &self.maps,
            },
            q,
        )
    }

    fn air_use_sent(&mut self, blocks: &[(BlockPos, u32)]) {
        for &(p, raw) in blocks {
            let s = ghast_data::v1_12::BlockState::from_raw_vanilla(raw as u16);
            log::debug!("item use set {} at {p:?}", s.block().name());
            self.world.set_block_state(p.x, p.y, p.z, s);
        }
    }

    fn place_sent(&mut self, p: &crate::sim::predict::PlaceSent<'_>) -> bool {
        // 1.12.2: the oracle-proven rules (`ghast_data::v1_12::place`), for the hand that
        // placed; what they do not decide is the server's block update
        let player = self.player.bb;
        let used = crate::sim::place112::sent(&mut self.world, &player, p);
        log::debug!("place at {:?}: item used {used}", p.pos);
        used
    }

    fn place_suppressed(&self, pos: BlockPos, face: crate::common::Face, held: u16) -> bool {
        use ghast_data::v1_12::{Block, BlockState};
        // Anvils and slab items (stone, wooden, red sandstone, purpur): not decided.
        const UNDECIDED: &[u16] = &[44, 126, 145, 182, 205];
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
            // World.hasEntityIn (spectators left out by getEntitiesIn): the entities whose
            // client position the sim keeps (with entity tracking). Not decided: the others
            // (minecarts, armor stands, bats, parrots, TNT, falling blocks, riders).
            |cube| match (self.near.as_deref(), self.entities.as_ref()) {
                (Some(n), Some(t)) => n.blocks_building(t, &self.world, cube),
                _ => false,
            },
        )
    }

    #[cfg(test)]
    fn set_player_pos(&mut self, p: Vec3) {
        self.player.set_position(p.x, p.y, p.z);
    }

    fn held_item(&self, id: u16, count: u8, efficiency: u8) -> HeldItem {
        held_item_facts(DataSet::V1_12, id, count, efficiency)
    }

    fn step(
        &mut self,
        pose: &mut Pose,
        controls: Controls,
        using_item: bool,
        entity_id: i32,
        out: &mut Vec<Outbound>,
    ) {
        self.packets.clear();
        if let Some(r) = &mut self.rec {
            // From the first tick the player really ticks: until its column is there it is not
            // added to the world (no move, no packet), which the replay's setup cannot express.
            if !r.started() && self.player.added_to_chunk {
                let own = self
                    .entities
                    .as_ref()
                    .and_then(|t| t.self_id())
                    .unwrap_or(self.glide.own_id);
                r.entity_id = Some(own);
                r.start_1_12(&self.player);
            }
            let w = &self.world;
            r.observe(self.player.pos, |x, y, z| {
                w.is_column_loaded(x >> 4, z >> 4)
                    .then(|| w.block_state(x, y, z).map_or(0, |s| u32::from(s.raw())))
            });
            match self.ride.as_deref() {
                Some(Ride12 {
                    seat: Seat12::Mount(_),
                    id,
                    ..
                }) if r.vehicles.contains(id) => {}
                Some(Ride12 {
                    seat: Seat12::Mount(_),
                    ..
                }) => r.note_once("riding a mount whose spawn was not recorded: not representable"),
                Some(_) => r.note_once("riding a boat or minecart not representable"),
                None if self.glide_on => r.note_once("gliding not representable"),
                None if self
                    .near
                    .as_deref()
                    .is_some_and(|n| !n.idle() && !n.only(&r.vehicles)) =>
                {
                    r.note_once("entity pushes and collisions not representable");
                }
                None => {}
            }
        }
        let riding = self.ride.is_some();
        if !riding && !self.pistons.is_empty() {
            self.step_pistons(pose, controls, using_item);
        } else if riding {
            match self.ride.as_deref().map(|r| &r.seat) {
                Some(Seat12::Cart(_)) => self.step_cart(pose, controls),
                Some(Seat12::Mount(_)) => self.step_mount(pose, controls),
                _ => self.step_ride(pose, controls),
            }
        } else if self.glide_on {
            self.step_ext(pose, controls, using_item);
        } else if self.near.as_deref().is_some_and(|n| !n.idle()) {
            self.step_near(pose, controls, using_item);
        } else {
            let input = ghast_physics::TickInput {
                keys: keys(controls),
                yaw: pose.yaw,
                pitch: pose.pitch,
                using_item,
            };
            ghast_physics::v1_12::tick(&mut self.player, &input, &self.world, &mut self.packets);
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
            let input = ghast_physics::TickInput {
                keys: keys(controls),
                yaw: pose.yaw,
                pitch: pose.pitch,
                using_item,
            };
            r.tick(
                &input,
                &crate::record::state_1_12(&self.player),
                &self.packets,
            );
        }
        push_packets(&self.packets, entity_id, out);
        sync_pose_12(pose, &self.player);
        // A moving world border advances with the client's clock.
        self.world.advance_time(50);
    }
}

fn sync_pose_12(pose: &mut Pose, p: &ghast_physics::v1_12::PlayerState) {
    pose.pos = Vec3::new(p.pos[0], p.bb.min_y, p.pos[2]);
    pose.motion = Vec3::new(p.vel[0], p.vel[1], p.vel[2]);
    pose.yaw = p.yaw;
    pose.pitch = p.pitch;
    pose.on_ground = p.on_ground;
    pose.flying = p.abilities.flying;
    pose.sneaking = p.sneaking();
    pose.sprinting = p.sprinting;
}

// ---- 1.12.2: entities pushing the player, entities it collides with --------------------------

/// What a tracked entity does to the 1.12 player on the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class12 {
    /// A living entity: `tickCramming` pushes the player; interpolates over 3 ticks.
    Living,
    /// Another player: pushes like a living entity unless it is a spectator.
    Player,
    /// A boat: pushes from its tick, solid for the player; interpolates over 10 ticks.
    Boat,
    /// A shulker: pushes like a living entity, solid while alive; never interpolates (the
    /// client snaps it to its attached block).
    Shulker,
    /// A minecart (every kind): only blocks a boat the player rides; interpolates over 5 ticks.
    Cart,
    /// A parrot: only blocks a boat the player rides; interpolates over 3 ticks.
    Parrot,
}

impl Class12 {
    /// Only matters for a boat the player rides (not pushing, not solid for the player).
    fn boat_only(self) -> bool {
        matches!(self, Class12::Cart | Class12::Parrot)
    }
}

/// The 1.12 class of a tracked entity, `None` when it neither pushes nor collides nor blocks a
/// boat: bats, armor stands, the ender dragon, items, projectiles, …
fn class_12(e: &ghast_entity::Entity) -> Option<Class12> {
    use ghast_entity::EntityType as T;
    match e.entity_type() {
        T::Player => Some(Class12::Player),
        // Spawn-object type 1.
        T::LegacyObject(1) => Some(Class12::Boat),
        T::LegacyObject(10) => Some(Class12::Cart),
        t @ T::LegacyMob(_) => match ghast_entity::v1_12::info(t)?.name {
            "shulker" => Some(Class12::Shulker),
            "parrot" => Some(Class12::Parrot),
            "bat" | "armor_stand" | "ender_dragon" => None,
            _ => Some(Class12::Living),
        },
        _ => None,
    }
}

/// How far from the player boats break lily pads in the client's world here (vanilla: every
/// ticking boat; the server breaks them as well and sends the change).
const LILY_PAD_REACH: f64 = 16.0;

/// The client side of one entity that pushes the player or is solid for it.
#[derive(Clone, Debug)]
struct Client12 {
    id: i32,
    /// Order in the client's entity list (spawn order).
    seq: u64,
    class: Class12,
    /// Client position (`x`, `y`, `z` after the interpolation steps so far; a shulker's is
    /// the server's, see [`Client12::placed`]).
    pos: [f64; 3],
    /// Interpolation target and remaining steps (`serverX`… / `bodyTrackingIncrements`, the
    /// boat's own fields).
    target: [f64; 3],
    steps: u8,
    /// Size (from the tracker at spawn and after each metadata packet).
    dims: ghast_data::EntityDimensions,
    /// Position and box as the client has them now (from `pos`).
    at: [f64; 3],
    bb: ghast_physics::math::Aabb,
    /// A player's profile name from its tab-list entry at spawn (`OtherClientPlayerEntity`
    /// keeps that profile: its scoreboard name for the team rules).
    name: Option<Box<str>>,
    /// A boat: the box and world version of its last lily pad scan (a boat that has not moved
    /// in an unchanged world breaks nothing new).
    scanned: Option<(ghast_physics::math::Aabb, u32)>,
    /// `onGround` of the client copy: the last move packet's, or where a piston's push left it.
    on_ground: bool,
    /// `isInWeb`, the piston budget of the current world tick (the client's own moves).
    in_web: bool,
    carry: ghast_physics::v1_12::PistonCarry,
    /// The chunk entity list it is filed in (chunk x, section y, chunk z) and its place there
    /// (`World.getEntitiesIn` order).
    section: [i32; 3],
    list_seq: u64,
    /// A piston moved it since its last tick (a shulker sits back on its block at its tick,
    /// after its own pushes).
    pushed: bool,
    /// A shulker with an attached block (entity data 13): its tick puts it back there.
    attached: bool,
}

/// A shulker's attached block (1.12 entity data 13, an optional block position) is set.
fn shulker_attached(e: &ghast_entity::Entity) -> bool {
    matches!(
        e.metadata().get(13),
        Some(ghast_entity::MetaValue::OptBlockPos(Some(_)))
    )
}

impl Client12 {
    /// Recomputes [`Client12::at`] / [`Client12::bb`] from the position.
    fn placed(&mut self) {
        if self.class == Class12::Shulker {
            // ShulkerEntity.tick snaps it to its attached block (the server keeps that block
            // under the position it sends): the unit cube there.
            let [x, y, z] = self.pos;
            let (x, y, z) = (x.floor() + 0.5, y.floor(), z.floor() + 0.5);
            self.at = [x, y, z];
            self.bb =
                ghast_physics::math::Aabb::new(x - 0.5, y, z - 0.5, x + 0.5, y + 1.0, z + 0.5);
        } else {
            self.at = self.pos;
            self.bb = self
                .dims
                .bounding_box(self.pos[0], self.pos[1], self.pos[2]);
        }
    }

    /// The boat the client moves: its position and box as the move left them (the box is
    /// not the one its position would give).
    fn follow(&mut self, pos: [f64; 3], bb: ghast_physics::math::Aabb) {
        self.pos = pos;
        self.at = pos;
        self.bb = bb;
    }

    /// `updateTrackedPositionAndAngles` with the client's step count: 10 for boats, 3 else.
    /// A shulker ignores it; the client snaps it to its attached block, which the server keeps
    /// under the position it sends (so it follows that position here).
    fn interpolate_to(&mut self, target: [f64; 3]) {
        match self.class {
            Class12::Shulker => {
                self.pos = target;
                self.target = target;
                self.placed();
            }
            Class12::Boat => {
                self.target = target;
                self.steps = 10;
            }
            Class12::Living | Class12::Player | Class12::Parrot => {
                self.target = target;
                self.steps = 3;
            }
            // AbstractMinecartEntity.updateTrackedPositionAndAngles: the packet's 3 steps + 2.
            Class12::Cart => {
                self.target = target;
                self.steps = 5;
            }
        }
    }

    /// One interpolation step of the entity's client tick.
    #[inline]
    fn step(&mut self) {
        let pushed = std::mem::take(&mut self.pushed);
        if (pushed && self.class == Class12::Shulker && self.attached)
            || (self.class == Class12::Cart && self.steps == 0)
        {
            // ShulkerEntity.tick: back on its attached block; a minecart's client tick sets
            // its position (the box follows it) when it does not interpolate.
            self.placed();
        }
        if self.steps > 0 {
            let n = f64::from(self.steps);
            for k in 0..3 {
                self.pos[k] += (self.target[k] - self.pos[k]) / n;
            }
            self.steps -= 1;
            self.placed();
        }
    }
}

/// `true` when box `b` is farther than `r` from the box `p`.
#[inline]
fn far(b: &ghast_physics::math::Aabb, p: &ghast_physics::math::Aabb, r: [f64; 3]) -> bool {
    b.max_x < p.min_x - r[0]
        || b.min_x > p.max_x + r[0]
        || b.max_y < p.min_y - r[1]
        || b.min_y > p.max_y + r[1]
        || b.max_z < p.min_z - r[2]
        || b.min_z > p.max_z + r[2]
}

/// 1.12 entities around the player as the client moves them: positions after the client's
/// interpolation (the tracker keeps the server's), pushes after the player's tick
/// (`World.tickEntities`: entities spawned after the player tick after it) and the boxes it
/// collides with (`World.doesBoxCollide`). Riding (the bot or the other entity) is not
/// modelled: such entities neither push nor collide here.
#[derive(Debug, Default)]
pub(crate) struct Near12 {
    /// Every tracked entity that pushes or collides (dense; `index` finds one by id).
    list: Vec<Client12>,
    index: std::collections::HashMap<i32, u32>,
    seq: u64,
    /// Boats in `list`.
    boats: usize,
    /// Entries in `list` that only matter for a ridden boat ([`Class12::boat_only`]).
    boat_only: usize,
    /// Boats and minecarts destroyed since the player's last tick: vanilla's world keeps them in
    /// their chunk's entity list until its entity loop reaches them, after the player moved.
    ghosts: Vec<Ghost12>,
    /// The boat the player rides and the client moves ([`Sim12`]'s): its entry follows the
    /// client's boat, the server's moves of it are ignored (`onEntityPosition` /
    /// `onEntityUpdate` skip an entity the client controls) and it is left out of the boxes.
    pub(super) ridden: Option<i32>,
    /// Scratch: the boxes the ridden boat collides with.
    boat_solids: Vec<ghast_physics::math::Aabb>,
    /// Scratch: this tick's solid boxes, pushers and broken lily pads.
    solids: Vec<ghast_physics::math::Aabb>,
    pushers: Vec<(u64, ghast_physics::v1_12::Pusher)>,
    lily_pads: Vec<[i32; 3]>,
    /// Bumped by every block packet (lily pads may have appeared).
    pub(super) world_version: u32,
    /// The teams' collision rules (`teams` packets).
    pub(super) teams: super::teams::Teams,
    /// Insertions into chunk entity lists so far (orders the lists).
    list_seq: u64,
    /// The local player's chunk entity list and place in it (`None` before its first tick
    /// in a loaded column).
    pub(super) me: Option<([i32; 3], u64)>,
    /// The living mounts the client watches, from their spawn packets on (see
    /// [`ghast_physics::v1_12::Mount::watched`]): what the player boards.
    watched: Vec<(i32, ghast_physics::v1_12::Mount)>,
}

/// Where an entity of the piston phase is kept: the near-entity model's list, or only the
/// tracker (by id).
#[derive(Clone, Copy, Debug)]
enum Kept {
    Near(usize),
    Extra(i32),
}

/// The chunk entity list of a position: chunk x, section y (0..16), chunk z.
fn section_of(p: [f64; 3]) -> [i32; 3] {
    let f = |v: f64| (v.floor() as i32) >> 4;
    [f(p[0]), f(p[1]).clamp(0, 15), f(p[2])]
}

/// A destroyed boat or minecart still in its chunk's entity list (see [`Near12::ghosts`]).
#[derive(Clone, Copy, Debug)]
struct Ghost12 {
    /// Its place in the entity list (it leaves the chunk when the loop reaches it).
    seq: u64,
    bb: ghast_physics::math::Aabb,
    /// A minecart (blocks a ridden boat only), else a boat.
    cart: bool,
}

/// The first VarInt of a body (the entity id of spawn and move packets).
fn first_varint(body: &[u8]) -> Option<i32> {
    let mut v: u32 = 0;
    for (k, &b) in body.iter().take(5).enumerate() {
        v |= u32::from(b & 0x7f) << (7 * k);
        if b & 0x80 == 0 {
            return Some(v as i32);
        }
    }
    None
}

impl Near12 {
    /// Nothing that pushes the walking player or is solid for it.
    fn idle(&self) -> bool {
        self.list.len() == self.boat_only && self.ghosts.iter().all(|g| g.cart)
    }

    /// Every entity in the model is one of `ids` (a recording's vehicles: representable).
    fn only(&self, ids: &[i32]) -> bool {
        self.ghosts.is_empty() && self.list.iter().all(|c| ids.contains(&c.id))
    }

    fn get_mut(&mut self, id: i32) -> Option<&mut Client12> {
        let &k = self.index.get(&id)?;
        self.list.get_mut(k as usize)
    }

    /// Follows one entity packet the tracker has just applied.
    fn packet(&mut self, t: &ghast_entity::v1_12::Tracker, raw: &RawPacket) {
        use ghast_protocol::v1_12_2::play::clientbound::id;
        match raw.id {
            id::LOGIN | id::RESPAWN => {
                self.watched.clear();
                self.list.clear();
                self.index.clear();
                self.boats = 0;
                self.boat_only = 0;
                self.ghosts.clear();
                self.ridden = None;
                self.me = None;
                if raw.id == id::LOGIN {
                    // A new play phase: a new client scoreboard.
                    self.teams.clear();
                }
            }
            id::SPAWN_ENTITY | id::SPAWN_ENTITY_LIVING | id::NAMED_ENTITY_SPAWN => {
                let Some(eid) = first_varint(&raw.body) else {
                    return;
                };
                // ClientWorld.addEntity: an entity with the same id leaves the world first.
                self.remove(eid);
                if let Some(e) = t.get(eid)
                    && let Some(class) = class_12(e)
                    && let Some(dims) = e.dimensions()
                {
                    self.seq += 1;
                    self.boats += usize::from(class == Class12::Boat);
                    self.boat_only += usize::from(class.boat_only());
                    let pos = e.position();
                    let mut c = Client12 {
                        id: eid,
                        seq: self.seq,
                        class,
                        pos,
                        target: pos,
                        steps: 0,
                        dims,
                        at: pos,
                        bb: ghast_physics::math::Aabb::FULL,
                        name: t.player_name(eid).map(Into::into),
                        scanned: None,
                        on_ground: false,
                        in_web: false,
                        carry: Default::default(),
                        // `World.spawnEntity`: into its chunk's list at once.
                        section: section_of(pos),
                        list_seq: {
                            self.list_seq += 1;
                            self.list_seq
                        },
                        pushed: false,
                        attached: class == Class12::Shulker && shulker_attached(e),
                    };
                    c.placed();
                    self.index.insert(eid, self.list.len() as u32);
                    self.list.push(c);
                }
            }
            id::ENTITY_TELEPORT => {
                let Some(eid) = first_varint(&raw.body) else {
                    return;
                };
                if self.ridden == Some(eid) {
                    return;
                }
                if let (Some(c), Some(e)) = (self.get_mut(eid), t.get(eid)) {
                    c.on_ground = e.on_ground();
                    let d = e.position();
                    // onEntityPosition: a teleport within 1/32 (1/64 vertically) of the client
                    // position keeps it and ends the interpolation.
                    #[allow(clippy::neg_cmp_op_on_partial_ord)]
                    let tiny = !((c.pos[0] - d[0]).abs() >= 0.03125)
                        && !((c.pos[1] - d[1]).abs() >= 0.015625)
                        && !((c.pos[2] - d[2]).abs() >= 0.03125);
                    if tiny && c.class != Class12::Shulker {
                        c.target = c.pos;
                        c.steps = 0;
                    } else {
                        c.interpolate_to(d);
                    }
                }
            }
            id::REL_ENTITY_MOVE | id::ENTITY_MOVE_LOOK | id::ENTITY_LOOK | id::ENTITY => {
                // onEntityUpdate: towards the tracked position (1/4096 grid on every axis).
                let Some(eid) = first_varint(&raw.body) else {
                    return;
                };
                if self.ridden == Some(eid) {
                    return;
                }
                if let (Some(c), Some(e)) = (self.get_mut(eid), t.get(eid)) {
                    c.on_ground = e.on_ground();
                    c.interpolate_to(e.position());
                }
            }
            id::ENTITY_METADATA => {
                // Size variants (babies, slime sizes) follow the metadata.
                let Some(eid) = first_varint(&raw.body) else {
                    return;
                };
                if let (Some(c), Some(e)) = (self.get_mut(eid), t.get(eid))
                    && c.class == Class12::Shulker
                {
                    c.attached = shulker_attached(e);
                }
                if let (Some(c), Some(e)) = (self.get_mut(eid), t.get(eid))
                    && let Some(d) = e.dimensions()
                    && d != c.dims
                {
                    c.dims = d;
                    c.placed();
                }
            }
            id::ENTITY_DESTROY => {
                let mut r = ghast_protocol::Reader::new(&raw.body);
                let Ok(n) = r.read_varint() else { return };
                for _ in 0..n.max(0) {
                    let Ok(eid) = r.read_varint() else { return };
                    self.remove(eid);
                }
            }
            _ => {}
        }
    }

    fn remove(&mut self, eid: i32) {
        let Some(k) = self.index.remove(&eid) else {
            return;
        };
        let c = self.list.swap_remove(k as usize);
        if let Some(moved) = self.list.get(k as usize) {
            self.index.insert(moved.id, k);
        }
        if c.class == Class12::Boat {
            self.boats -= 1;
        }
        self.boat_only -= usize::from(c.class.boat_only());
        if matches!(c.class, Class12::Boat | Class12::Cart) {
            self.ghosts.push(Ghost12 {
                seq: c.seq,
                bb: c.bb,
                cart: c.class == Class12::Cart,
            });
        }
    }

    /// The entity takes part (its column is loaded, it rides nothing and carries nothing).
    fn present(
        t: &ghast_entity::v1_12::Tracker,
        world: &ghast_world::v1_12::World,
        c: &Client12,
    ) -> bool {
        let Some(e) = t.get(c.id) else { return false };
        // A vehicle carrying others still pushes and is solid (the bot is not in it: its own
        // vehicle is left out by the callers); a rider sits where its vehicle puts it (players
        // in boats, see `seat_riders`), others are not modelled.
        e.vehicle().is_none()
            && world.is_column_loaded((c.at[0].floor() as i32) >> 4, (c.at[2].floor() as i32) >> 4)
    }

    /// `World.hasEntityIn(box)` over these entities: one of them (not riding, not a spectator
    /// player) overlaps `cube` at its client position (`Box.intersects`).
    fn blocks_building(
        &self,
        t: &ghast_entity::v1_12::Tracker,
        world: &ghast_world::v1_12::World,
        cube: &ghast_physics::math::Aabb,
    ) -> bool {
        self.list.iter().any(|c| {
            !c.class.boat_only()
                && crate::sim::predict::boxes_intersect(&c.bb, cube)
                && Self::present(t, world, c)
                && !(c.class == Class12::Player
                    && t.get(c.id)
                        .is_some_and(|e| t.tab_game_mode(&e.uuid()) == Some(3)))
        })
    }

    /// This tick's boxes the player collides with: boats and live shulkers within reach of any
    /// move of the tick, and the boats destroyed since the last tick. In the boat the client
    /// moves ([`Near12::ridden`], the passenger's tick at the boat's place in the entity list):
    /// the same without that boat, and only the destroyed boats after it in the list.
    fn solids(
        &mut self,
        t: &ghast_entity::v1_12::Tracker,
        world: &ghast_world::v1_12::World,
        p: &ghast_physics::v1_12::PlayerState,
    ) {
        self.solids.clear();
        let own = self
            .ridden
            .and_then(|id| self.index.get(&id).map(|&k| (id, k)));
        let after = own.map_or(0, |(_, k)| self.list[k as usize].seq);
        let riding = own.is_none() && t.me().is_some_and(|m| m.vehicle().is_some());
        let reach = |v: f64| v.abs() + 3.0;
        let r = [reach(p.vel[0]), reach(p.vel[1]), reach(p.vel[2])];
        for c in &self.list {
            if !matches!(c.class, Class12::Boat | Class12::Shulker)
                || own.is_some_and(|(id, _)| id == c.id)
                || far(&c.bb, &p.bb, r)
                || riding
                || !Self::present(t, world, c)
            {
                continue;
            }
            // ShulkerEntity.getBox: only while alive.
            if c.class == Class12::Shulker
                && !t
                    .get(c.id)
                    .and_then(ghast_entity::v1_12::health)
                    .is_none_or(|h| h > 0.0)
            {
                continue;
            }
            self.solids.push(c.bb);
        }
        self.solids.extend(
            self.ghosts
                .iter()
                .filter(|g| !g.cart && g.seq > after)
                .map(|g| g.bb),
        );
    }

    /// The boxes the ridden boat collides with when it ticks (`World.doesBoxCollide` for the
    /// boat, `v1_12::blocks_boat`): the entities within reach of its move (`bb` grown by
    /// `reach`) whose column is loaded, at their client positions (the ones before the boat in
    /// the entity list have stepped this tick), and the destroyed boats and minecarts after it
    /// in the list. Left out: the boat itself, entities riding it with the player, spectator
    /// players, and entities that ride something (their seat is not followed here).
    fn boat_solids(
        &mut self,
        t: &ghast_entity::v1_12::Tracker,
        world: &ghast_world::v1_12::World,
        bb: &ghast_physics::math::Aabb,
        reach: [f64; 3],
    ) {
        self.boat_solids.clear();
        let Some(own) = self.ridden else { return };
        let after = self
            .index
            .get(&own)
            .map_or(0, |&k| self.list[k as usize].seq);
        for c in &self.list {
            if c.id == own || far(&c.bb, bb, reach) {
                continue;
            }
            let Some(e) = t.get(c.id) else { continue };
            if e.vehicle().is_some()
                || !world
                    .is_column_loaded((c.at[0].floor() as i32) >> 4, (c.at[2].floor() as i32) >> 4)
            {
                continue;
            }
            let alive = || ghast_entity::v1_12::health(e).is_none_or(|h| h > 0.0);
            let blocks = match c.class {
                Class12::Boat => true,
                Class12::Cart => true,
                Class12::Parrot => true,
                Class12::Shulker => alive(),
                Class12::Player => {
                    t.tab_game_mode(&e.uuid()) != Some(3)
                        && alive()
                        && !ghast_physics::v1_12::entity_climbing(world, c.at, c.bb.min_y)
                }
                Class12::Living => {
                    let name = ghast_entity::v1_12::info(e.entity_type()).map_or("", |i| i.name);
                    ghast_physics::v1_12::blocks_boat(
                        name,
                        true,
                        alive(),
                        ghast_physics::v1_12::entity_climbing(world, c.at, c.bb.min_y),
                        !e.passengers().is_empty(),
                    )
                }
            };
            if blocks {
                self.boat_solids.push(c.bb);
            }
        }
        self.boat_solids.extend(
            self.ghosts
                .iter()
                .filter(|g| g.seq > after && !far(&g.bb, bb, reach))
                .map(|g| g.bb),
        );
    }

    /// The entities' client ticks after the player's: one interpolation step each, the lily
    /// pads the boats near the player break (`lily_pads_broken_by_boat`; farther ones are left
    /// to the server), and the entities whose tick pushes the player, in tick order, into
    /// `pushers` (when `pushing`).
    fn tick(
        &mut self,
        t: &ghast_entity::v1_12::Tracker,
        world: &ghast_world::v1_12::World,
        p: &ghast_physics::math::Aabb,
        pushing: bool,
        profile_name: &str,
        seqs: std::ops::Range<u64>,
    ) {
        use ghast_physics::v1_12::{PushKind, Pusher};
        self.pushers.clear();
        self.lily_pads.clear();
        let version = self.world_version;
        let ridden = self.ridden;
        let mut list_seq = self.list_seq;
        for c in &mut self.list {
            // The boat the client moves ticks with the player (the sim's).
            if !seqs.contains(&c.seq) || ridden == Some(c.id) {
                continue;
            }
            // A shulker a piston moved pushes from there before it sits back.
            let pre = (c.pushed && c.class == Class12::Shulker).then_some((c.at, c.bb));
            c.step();
            // `updateEntityWithOptionalForce`: a new chunk entity list after its tick.
            let sec = section_of(c.at);
            if sec != c.section {
                list_seq += 1;
                c.section = sec;
                c.list_seq = list_seq;
            }
            if c.class == Class12::Boat
                && c.scanned != Some((c.bb, version))
                && !far(&c.bb, p, [LILY_PAD_REACH; 3])
                && Self::present(t, world, c)
            {
                ghast_physics::v1_12::lily_pads_broken_by_boat(world, &c.bb, &mut self.lily_pads);
                c.scanned = Some((c.bb, version));
            }
            // Boats reach 0.2 farther; nothing else can touch the player.
            if !pushing
                || c.class.boat_only()
                || far(&pre.map_or(c.bb, |x| x.1), p, [0.25; 3])
                || !Self::present(t, world, c)
            {
                continue;
            }
            let Some(e) = t.get(c.id) else { continue };
            // A spectator player has noClip (set in its tick) and pushes nothing.
            if c.class == Class12::Player && t.tab_game_mode(&e.uuid()) == Some(3) {
                continue;
            }
            // EntityPredicate.method_13025: the pusher's and the player's team rules.
            if self.teams.any_rule() {
                let mut buf = [0u8; 36];
                let name: &str = match &c.name {
                    Some(n) => n,
                    None => e.uuid().hyphenated().encode_lower(&mut buf),
                };
                if !self.teams.may_push(name, profile_name) {
                    continue;
                }
            }
            let kind = if c.class == Class12::Boat {
                PushKind::Boat
            } else {
                PushKind::Living
            };
            let (at, bb) = pre.unwrap_or((c.at, c.bb));
            // Room after each entry for its passengers (they tick right after it).
            self.pushers.push((c.seq * 4, Pusher::new(at, bb, kind)));
        }
        self.list_seq = list_seq;
        if self.boats > 0 {
            self.seat_riders(t, p, pushing, profile_name, &seqs);
        }
        self.pushers.sort_unstable_by_key(|x| x.0);
    }

    /// `updatePassenger` of the ticked boats: their player passengers push the player (when it
    /// is not in the same boat) from where they were after their own interpolation step, then
    /// sit in their seats (`BoatEntity.updatePassengerPosition`, the boat's yaw as the server
    /// last sent it). Riders of other vehicles are not modelled.
    #[cold]
    #[inline(never)]
    fn seat_riders(
        &mut self,
        t: &ghast_entity::v1_12::Tracker,
        p: &ghast_physics::math::Aabb,
        pushing: bool,
        profile_name: &str,
        seqs: &std::ops::Range<u64>,
    ) {
        use ghast_physics::v1_12::{PushKind, Pusher};
        let me = t.self_id();
        for k in 0..self.list.len() {
            let c = &self.list[k];
            if c.class != Class12::Boat || !seqs.contains(&c.seq) || self.ridden == Some(c.id) {
                continue;
            }
            let Some(v) = t.get(c.id) else { continue };
            let n = v.passengers().len();
            if n == 0 || v.vehicle().is_some() {
                continue;
            }
            let ours = me.is_some_and(|me| v.passengers().contains(&me));
            let (vseq, vpos, vyaw) = (c.seq, c.at, v.yaw());
            for (i, &pid) in v.passengers().iter().enumerate() {
                let Some(&j) = self.index.get(&pid) else {
                    continue;
                };
                let r = &self.list[j as usize];
                if r.class != Class12::Player {
                    continue;
                }
                if pushing
                    && !ours
                    && !far(&r.bb, p, [0.25; 3])
                    && t.get(pid)
                        .is_some_and(|e| t.tab_game_mode(&e.uuid()) != Some(3))
                {
                    let allowed = !self.teams.any_rule() || {
                        let mut buf = [0u8; 36];
                        let name: &str = match &r.name {
                            Some(n) => n,
                            None => t
                                .get(pid)
                                .map_or("", |e| e.uuid().hyphenated().encode_lower(&mut buf)),
                        };
                        self.teams.may_push(name, profile_name)
                    };
                    if allowed {
                        let pusher = Pusher::new(r.at, r.bb, PushKind::Living);
                        self.pushers
                            .push((vseq * 4 + 1 + (i as u64).min(2), pusher));
                    }
                }
                // The seat: 0.2 forward / 0.6 back of two along the boat's yaw, the player's
                // -0.35 below the boat's -0.1.
                let g = (-0.1f64 + -0.35f64) as f32;
                let f: f32 = if n > 1 {
                    if i == 0 { 0.2 } else { -0.6 }
                } else {
                    0.0
                };
                let a = -vyaw * (std::f64::consts::PI / 180.0) as f32
                    - std::f64::consts::FRAC_PI_2 as f32;
                let (cs, sn) = (ghast_physics::math::cos(a), ghast_physics::math::sin(a));
                let fx = f64::from(f);
                let pos = [
                    vpos[0] + (fx * f64::from(cs) + 0.0 * f64::from(sn)),
                    vpos[1] + f64::from(g),
                    vpos[2] + (0.0 * f64::from(cs) - fx * f64::from(sn)),
                ];
                let r = &mut self.list[j as usize];
                r.pos = pos;
                r.placed();
            }
        }
    }
}
