//! The world and movement of the modern versions (26.1+): the chunk store of `ghast-world` and
//! the modern physics (`ghast_physics::modern`, bit-exact against each version's client),
//! written once and mounted per version by `sim/v26_x.rs` (the parent module, `super`), which
//! supplies the version's crates (`data`, `world`, `entity`, `inv`, `proto`, `pick`), its
//! physics rule set (`Rules`) and its tables. Entity type ids are resolved by name from the
//! version's data set ([`EntityIds`]).

use super::Rules;
use super::data::BlockState;
use ghast_physics::modern::{self, AttributeKind, ModifierId};
use ghast_protocol::{BlockPos, RawPacket};

use crate::common::{Abilities, AttributeUpdate, Controls, Outbound, Pose, Teleport, Vec3};
use crate::hands::{BlockQuery, HeldItem};
use crate::sim::*;

/// A modern version's chunk store and vanilla-exact modern physics.
pub(crate) struct ModernSim {
    world: super::world::World,
    player: modern::PlayerState,
    packets: ghast_physics::Packets,
    /// 26.3 (`Rules::SEND_AFTER_ENTITIES`): this tick's player tick ran among moving blocks,
    /// so its movement packets are built after the block-entity phase.
    piston_step: bool,
    /// Those packets are built and wait for [`Sim::send_changes`].
    send_due: bool,
    /// Block changes since the last drain (position, state id), when collected.
    updates: BlockUpdates,
    /// `mining_efficiency`, `block_break_speed`, `submerged_mining_speed` (digging).
    mining: [modern::Attribute; 3],
    /// Conduit power amplifier (digging).
    conduit_power: Option<i32>,
    /// `block_interaction_range`, `entity_interaction_range` (the crosshair).
    ranges: [modern::Attribute; 2],
    /// `Entity.xo/yo/zo`: the position at the start of the last tick (the pick's eye lerps
    /// from it).
    old_pos: [f64; 3],
    /// The entity tracker, when entities are tracked.
    entities: Option<super::entity::Tracker>,
    /// Join / respawn packets, replayed into a tracker started mid-session.
    session: SessionPackets,
    /// The level-load gate (`player_loaded`), oracle-proven on `joins.jsonl.gz`.
    gate: modern::LoadGate,
    /// `use_effects` of the item in use (see [`ModernSim::use_effects`]).
    use_effects: Option<(bool, f32)>,
    /// Movement state beyond `player`: gliding, attached rockets (and later mechanics).
    ext: modern::PlayerExt,
    /// What the client knows about entities that drive `ext` (own id, rockets).
    own: OwnEntity,
    /// `Level.rainLevel` from the weather game events (1 START_RAINING, 2 STOP_RAINING,
    /// 7 RAIN_LEVEL_CHANGE); the level rains above 0.2.
    rain_level: f32,
    /// The extension state can act this tick (gliding, a glider to start a glide, rockets, the
    /// riptide spin or counter, a launch made before the tick): set wherever `ext` gains such a
    /// state, recomputed after each extended tick. One flag keeps the plain tick's path lean.
    ext_active: bool,
    /// Riptide strength of the trident in the main / off hand (`held_use_inputs`).
    riptide: [f32; 2],
    /// With entity tracking: the boxes the player collides with this tick and the entities
    /// that push it after its tick (buffers kept between ticks).
    around: Around,
    /// With entity tracking: the scoreboard teams' collision rules (`set_player_team`).
    teams: Option<Box<crate::sim::teams::Teams>>,
    /// The player's scoreboard name (its team membership).
    profile_name: Box<str>,
    /// The vehicle the player rides and controls (`set_passengers` naming us).
    riding: Option<Riding>,
    /// Without entity tracking: a tracker of the vehicles only (boats and minecarts the player
    /// may ride), fed their spawn, move and passenger packets.
    vehicles: Option<Box<super::entity::Tracker>>,
    /// The boat the player left: it stays where the player drove it (the client moved it; the
    /// server sends no move for it) until the server moves it.
    parked: Option<Parked>,
    /// The mount the player controlled and left (parked): the client keeps ticking it (it slows
    /// down and is pushed off the player) and a boarding while it is parked rides it on.
    left_mount: Option<Box<modern::Mount>>,
    /// The answer to a server packet that goes out at once (`move_vehicle`).
    reply: Option<Outbound>,
    /// Grim compatibility (not vanilla, off by default): send the position on a tick whose
    /// feet height changed although the move stayed under the resend threshold.
    force_step: ForceStepPosition,
    /// Movement recording ([`crate::Client::record`]).
    rec: Option<Box<crate::record::Recorder>>,
    /// 26.2+: a movement attribute of `ext` (friction / air drag modifier, bounciness) is not
    /// at its default, so the extended tick runs (the plain tick reads the defaults).
    movement_attributes: bool,
    /// The packets the sim reads changed (boats appeared / are gone): rebuild the filter.
    filter_dirty: bool,
    /// Entities push the player (vanilla; off only by the client's non-vanilla opt-in).
    entity_push: bool,
    /// The level's `BlockStatePredictionHandler`: blocks broken on the client and the server's
    /// state of them until its `block_changed_ack`.
    predictions: crate::sim::predict::Sequenced<BlockState>,
    /// An ack moved the player back ([`Sim::take_snap`]).
    snapped: bool,
    /// The shared flags byte (entity data index 0) the server last sent for our entity.
    server_flags: Option<u8>,
    /// The absorption the server last sent for our entity (player entity data; 0 before any).
    absorption: f32,
    /// `absorption` changed since the engine last took it.
    absorption_dirty: bool,
    /// Blocks pistons move (the client runs the piston itself on a block-event packet).
    pistons: super::pistons::Pistons,
    /// World changes of the pistons, applied right away (kept to reuse the allocation).
    piston_edits: super::pistons::Edits,
    /// An unmodelled piston condition in the last tick (its packets, its step or its block
    /// entities): the player's `age` when it was raised ([`WorldView::piston_uncertain`]).
    piston_uncertain_at: Option<i32>,
    /// The client level's game time (`update_time`, one more per tick: the piston move limit),
    /// kept as `(time, age)`: the game time of the block-entity phase of the tick in which the
    /// player's `age` becomes `age + 1` (it counts on with the player's ticks).
    piston_clock: (i64, i32),
    /// What the pistons' moves of other entities carry between ticks, by entity id.
    piston_carry: Vec<(i32, super::pistons::PistonCarry)>,
    /// With entity tracking: the player's entity section and the tracker's entry clock
    /// ([`super::entity::Tracker::next_tick_seq`]) when it entered it (a section lists its
    /// entities in the order they entered it).
    /// `None` until the first tick in a level (the player enters it first).
    player_section: Option<((i32, u64), (u64, u64))>,
    /// Entities a piston moved into another entity section: the section and when (entry
    /// clock, then a counter): they come last in it.
    section_moves: Vec<SectionMove>,
    /// The counter of [`ModernSim::section_moves`] entries.
    section_moves_n: u64,
}

/// An entity a piston moved into another entity section: its id, the section
/// ([`section_order`]) and when (entry clock, counter).
type SectionMove = (i32, (i32, u64), (u64, u64));

/// A vehicle the player rides.
#[derive(Debug)]
enum Riding {
    /// A boat or raft: client-authoritative (`modern::tick_boat`).
    Boat { id: i32, boat: Box<modern::Boat> },
    /// A minecart: the server moves it, the player sits on it (`modern::tick_passenger`).
    Seat { id: i32 },
    /// A living mount (a horse): client-authoritative while the player controls it, else the
    /// server moves it (`modern::tick_mount` either way).
    Mount {
        id: i32,
        mount: Box<modern::Mount>,
        /// The tracker's position of it last tick: a change is a server move.
        tracked: Option<[f64; 3]>,
    },
}

impl Riding {
    fn id(&self) -> i32 {
        match self {
            Riding::Boat { id, .. } | Riding::Seat { id } | Riding::Mount { id, .. } => *id,
        }
    }
}

/// A boat or a mount the player drove and left.
#[derive(Debug, Clone, Copy)]
struct Parked {
    id: i32,
    pos: [f64; 3],
    bb: [f64; 6],
    /// The tracker's position of it when the player left (a different one: the server moved it).
    tracked: Option<[f64; 3]>,
    /// A living mount (it pushes like a mob and does not collide), not a boat.
    living: bool,
}

impl Parked {
    /// The parked position and box when `e` is the parked boat and the server has not moved it.
    fn of(this: Option<&Parked>, e: &ghast_entity::Entity) -> Option<([f64; 3], [f64; 6])> {
        let p = this?;
        (p.id == e.id() && p.tracked == Some(e.position())).then_some((p.pos, p.bb))
    }
}

/// The vehicle kinds the player can ride with modelled physics.
fn vehicle_kind(name: &str) -> Option<VehicleKind> {
    if let Some(k) = modern::BoatKind::from_entity_name(name) {
        Some(VehicleKind::Boat(k))
    } else if let Some(k) = modern::MountKind::from_entity_name(name) {
        Some(VehicleKind::Mount(k))
    } else if name.ends_with("minecart") {
        Some(VehicleKind::Cart)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
enum VehicleKind {
    Boat(modern::BoatKind),
    Mount(modern::MountKind),
    Cart,
}

/// Entity collision and pushing around the player (only with entity tracking).
#[derive(Debug, Default)]
struct Around {
    /// Collidable entity boxes (`canBeCollidedWith`), in `getEntities` section order.
    boxes: Vec<ghast_physics::math::Aabb>,
    /// Pushers of this tick: order key, push.
    /// Tick order, the pusher, and the id of a mount whose client motion takes the other half
    /// of the push (`None`: no such entity).
    pushers: Vec<(i64, modern::Pusher, Option<i32>)>,
    /// The player ticked since the last entity tick (pushes come after its tick).
    player_ticked: bool,
    /// The entities near the player that tick before it in the client's tick list (ticked
    /// early: their boxes are post-tick, their pushes come before the player's tick).
    pre: Vec<i32>,
}

/// Per entity type: the player collides with it (the version's `collides`).
const COLLIDES: u8 = 1;
/// Per entity type: its tick pushes the player like a living entity.
const PUSH_LIVING: u8 = 2;
/// Per entity type: its tick pushes the player like a boat.
const PUSH_BOAT: u8 = 4;

/// [`COLLIDES`] / [`PUSH_LIVING`] / [`PUSH_BOAT`] by entity type id.
fn entity_bits(e: &ghast_entity::Entity) -> u8 {
    static BITS: std::sync::OnceLock<Box<[u8]>> = std::sync::OnceLock::new();
    let bits = BITS.get_or_init(|| {
        let types = super::data::entity_types();
        let mut v = vec![
            0u8;
            types
                .iter()
                .map(|t| usize::from(t.id) + 1)
                .max()
                .unwrap_or(0)
        ];
        for t in types {
            let mut b = 0;
            if super::collides(t.name) {
                b |= COLLIDES;
            }
            match super::push_kind(t.name, t.is_living()) {
                Some(modern::PushKind::Living) => b |= PUSH_LIVING,
                Some(modern::PushKind::Boat) => b |= PUSH_BOAT,
                _ => {}
            }
            v[usize::from(t.id)] = b;
        }
        v.into_boxed_slice()
    });
    super::entity::entity_type(e).map_or(0, |t| bits.get(usize::from(t.id)).copied().unwrap_or(0))
}

/// The boxes the player may collide with this tick (`canBeCollidedWith`: boats, rafts, living
/// shulkers; its own vehicle excluded), and while riding the boxes its boat collides with
/// (`canVehicleCollide`: those and every living entity, not the player), near enough for any
/// move of this tick, each in `getEntities` section order. Only with entity tracking.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn collect_colliders(
    t: Option<&super::entity::Tracker>,
    parked: Option<&Parked>,
    p: &modern::PlayerState,
    vehicle: Option<i32>,
    boxes: &mut Vec<ghast_physics::math::Aabb>,
    boat_boxes: &mut Vec<ghast_physics::math::Aabb>,
    mounts: &[Mount],
) {
    boxes.clear();
    boat_boxes.clear();
    // Farther than any move of one tick can reach (the physics filters exactly); a boat moves
    // up to ~2 blocks a tick on ice.
    let extra = if vehicle.is_some() { 4.0 } else { 3.0 };
    let reach = |v: f64| v.abs() + extra;
    let (rx, ry, rz) = (reach(p.vel[0]), reach(p.vel[1]), reach(p.vel[2]));
    let mut found: Vec<((i32, u64), [f64; 6], bool)> = Vec::new();
    // The boat the player left, where it drove it (without the tracker it is the only one).
    if let Some(k) = parked
        && t.is_none_or(|t| t.get(k.id).is_none())
    {
        found.push((section_order(k.pos), k.bb, !k.living));
    }
    // Adult happy ghasts collide under conditions (`HappyGhast.canBeCollidedWith`).
    let ghast_ty = EntityIds::get().happy_ghast;
    let ghasts = mounts.iter().any(|m| m.ty == ghast_ty);
    let on_ghast =
        ghasts && vehicle.is_some_and(|v| mounts.iter().any(|m| m.id == v && m.ty == ghast_ty));
    for e in t.into_iter().flat_map(|t| t.iter()) {
        let bits = entity_bits(e);
        let living =
            vehicle.is_some() && super::entity::entity_type(e).is_some_and(|t| t.is_living());
        let ghast = if ghasts {
            mounts
                .iter()
                .find(|m| m.id == e.id() && m.ty == ghast_ty && !m.baby)
        } else {
            None
        };
        if bits & COLLIDES == 0 && !living && ghast.is_none() {
            continue;
        }
        if Some(e.id()) == vehicle {
            continue;
        }
        let Some((pos, b)) = Parked::of(parked, e).or_else(|| entity_box(e)) else {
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
        // isAlive: a dying shulker (health not above 0, NaN included) no longer collides.
        if !super::entity::alive(e) {
            continue;
        }
        let collides = bits & COLLIDES != 0
            || ghast.is_some_and(|g| {
                if vehicle.is_some() {
                    // The vehicle's move (a mount): kept still, or (for a ridden happy ghast)
                    // another ghast with passengers. A passenger's own move is not modelled.
                    g.stays_still || on_ghast && !e.passengers().is_empty()
                } else {
                    modern::happy_ghast_collides(g.stays_still, &aabb(b), p.pos[1])
                }
            });
        if !collides && !living {
            continue;
        }
        found.push((section_order(pos), b, collides));
    }
    // getEntities walks sections by x, then z / y.
    found.sort_by_key(|f| f.0);
    for (_, b, collides) in found {
        if collides {
            boxes.push(aabb(b));
        }
        if vehicle.is_some() {
            boat_boxes.push(aabb(b));
        }
    }
}

/// `Level.noCollision` without the entity part, for a tracked entity's moved interpolation
/// target: free of blocks and the border.
fn block_free(
    world: &super::world::World,
    level: &modern::LevelInfo,
    e: &ghast_entity::Entity,
    bb: [f64; 6],
) -> bool {
    let pos = e.position();
    modern::no_block_collision::<Rules, _>(
        world,
        level,
        pos,
        bb,
        &modern::CollisionContext {
            feet_y: pos[1],
            ..Default::default()
        },
    )
}

/// 26.3 `AbstractBedBlock.getSleepHeight` of the block at `pos`: the top of its outline shape
/// for a bed (`BedBlock`) or a straw bed (`StrawBedBlock`: the head half reads the foot half it
/// is connected to, `None` without one), `None` for any other block or an empty shape. The
/// entity tracker asks only on 26.3.
#[cold]
fn sleep_height(world: &super::world::World, pos: [i32; 3]) -> Option<f64> {
    use super::data::Property;
    let s = world.block_state(pos[0], pos[1], pos[2])?;
    let b = s.block();
    let shape_of = if b.data().flags & ghast_data::modern::block_flags::BED != 0 {
        s
    } else if b.name() == "straw_bed" {
        if s.get(Property::Part) == Some("head") {
            // getConnectedDirection: the head's foot lies opposite its facing
            let [dx, dz] = match s.get(Property::Facing)? {
                "north" => [0, 1],
                "south" => [0, -1],
                "west" => [1, 0],
                "east" => [-1, 0],
                _ => return None,
            };
            let foot = world.block_state(pos[0] + dx, pos[1], pos[2] + dz)?;
            if foot.block() != b || foot.get(Property::Part) != Some("foot") {
                return None;
            }
            foot
        } else {
            s
        }
    } else {
        return None;
    };
    let shape = shape_of.outline_shape();
    if shape.sizes == [0, 0, 0] {
        return None;
    }
    shape.ys.last().copied()
}

/// `SectionPos` of a position, as `getEntities` orders sections: x, then z, then y.
fn section_order(pos: [f64; 3]) -> (i32, u64) {
    let b = |v: f64| (v.floor() as i32) >> 4;
    let (x, y, z) = (b(pos[0]), b(pos[1]), b(pos[2]));
    (
        x,
        (u64::from(z as u32 & 0x3F_FFFF) << 20) | u64::from(y as u32 & 0xF_FFFF),
    )
}

/// Position and box of an entity, with the shulker's own rules where the tracker has no box (its
/// size follows the peek): `Shulker.setPos` snaps to the block (`floor(x) + 0.5`,
/// `floor(y + 0.5)`, `floor(z) + 0.5`) and the closed shell is the unit cube there
/// (`Shulker.makeBoundingBox` at peek 0, scale 1; an open shell, taller toward its attach face,
/// and a scaled shulker are not modelled).
fn entity_box(e: &ghast_entity::Entity) -> Option<([f64; 3], [f64; 6])> {
    if let Some(b) = e.bounding_box() {
        return Some((e.position(), b));
    }
    let t = super::entity::entity_type(e)?;
    (t.name == "shulker" && e.vehicle().is_none()).then(|| {
        let [x, y, z] = e.position();
        let (x, y, z) = (x.floor() + 0.5, (y + 0.5).floor(), z.floor() + 0.5);
        ([x, y, z], [x - 0.5, y, z - 0.5, x + 0.5, y + 1.0, z + 0.5])
    })
}

fn aabb(b: [f64; 6]) -> ghast_physics::math::Aabb {
    ghast_physics::math::Aabb::new(b[0], b[1], b[2], b[3], b[4], b[5])
}

/// The entity packets the modern movement reads without entity tracking: the player's own
/// shared flags and main arm, and firework rockets attached to it. Only those are decoded: a
/// packet is decoded past its entity id only when the id is ours or a rocket's.
#[derive(Debug, Default)]
struct OwnEntity {
    /// Our entity id (from the login packet).
    id: i32,
    /// The main arm per our own entity data (`DATA_PLAYER_MAIN_HAND`), else the client option.
    main_arm_left: bool,
    /// Firework rockets spawned but not (yet) known as attached to us: id, spawn position.
    rockets: Vec<(i32, [f64; 3])>,
    /// Mountable animals with an inventory screen (horses, llamas, nautili …): what their
    /// screen reads off them (`canUseSlot(SADDLE / BODY)`); pigs and striders (their saddle and
    /// boost).
    mounts: Vec<Mount>,
    /// The player holds a carrot on a stick / a warped fungus on a stick (either hand), as the
    /// engine reported before the step ([`Sim::hand_items`]).
    sticks: (bool, bool),
    /// The item ids in the main and the off hand the sticks were last read from.
    hands: [Option<i32>; 2],
    /// Some mount has a dash clock running (its position packets are looked at).
    dash_watch: bool,
}

/// A mount entity's screen facts, and what its ride reads off it.
#[derive(Debug, Clone)]
struct Mount {
    id: i32,
    /// `minecraft:entity_type` registry id.
    ty: i32,
    /// `AgeableMob.DATA_BABY_ID`.
    baby: bool,
    /// Index 18: `AbstractHorse.DATA_ID_FLAGS` (tamed = 2) or `TamableAnimal.DATA_FLAGS_ID`
    /// (tame = 4).
    flags: u8,
    /// Something is in its saddle slot (`entity_equipment` slot 7).
    saddled: bool,
    /// Its movement attributes, in packet order (applied when the player boards it).
    attrs: Vec<AttributeUpdate>,
    /// A pig's or strider's last boost time (`DATA_BOOST_TIME`; a boost started then).
    boost: Option<i32>,
    /// A happy ghast's `STAYS_STILL` (the server keeps it still: nobody steers it).
    stays_still: bool,
    /// A camel's pose is `SITTING` (`DATA_POSE`) and its `LAST_POSE_CHANGE_TICK`.
    camel_pose: (bool, i64),
    /// The player's age when the spawn packet came (the entity's first client tick comes after).
    spawned: i32,
    /// A camel's or nautilus' dash cooldown and `DASH` flag as of the player's age `dash.2`, and
    /// whether the client has it on the ground then (the last position packet's flag): run on
    /// lazily ([`modern::Mount::dash_clock`]) to the boarding.
    dash: (i32, bool, i32),
    grounded: bool,
}

impl OwnEntity {
    /// The server's `DASH` entity data for mount `k` nobody on this client rides: its dash
    /// state run on to now, then `onSyncedDataUpdated` (no cooldown before the entity's first
    /// tick).
    #[cold]
    fn dash_synced(&mut self, k: usize, dashing: bool, now: i32, grounded: bool) {
        let m = &mut self.mounts[k];
        if !(m.dash.0 > 0 || m.dash.1) {
            // No clock ran: the ground flag only matters from now on.
            m.grounded = grounded;
        }
        let state = m.dash_now(now);
        let Some(kind) = u16::try_from(m.ty)
            .ok()
            .and_then(super::data::entity_type)
            .and_then(|t| modern::MountKind::from_entity_name(t.name))
        else {
            return;
        };
        let (cd, on) = modern::Mount::dash_synced(kind, state, dashing, now != m.spawned);
        m.dash = (cd, on, now);
        self.dash_watch = true;
    }

    /// A position packet for mount `id` (its ground flag from the tracker now): a running dash
    /// clock is brought up to now with the flag it had before.
    #[cold]
    fn mount_moved(&mut self, id: i32, on_ground: bool, now: i32) {
        if let Some(m) = self.mounts.iter_mut().find(|m| m.id == id)
            && m.grounded != on_ground
        {
            let (cd, on) = m.dash_now(now);
            m.dash = (cd, on, now);
            m.grounded = on_ground;
        }
        self.dash_watch = self.mounts.iter().any(|m| m.dash.0 > 0 || m.dash.1);
    }
}

impl Mount {
    /// The dash state run on to the player's age `now`.
    fn dash_now(&self, now: i32) -> (i32, bool) {
        let Some(kind) = u16::try_from(self.ty)
            .ok()
            .and_then(super::data::entity_type)
            .and_then(|t| modern::MountKind::from_entity_name(t.name))
        else {
            return (self.dash.0, self.dash.1);
        };
        let ticks = u32::try_from(now.wrapping_sub(self.dash.2)).unwrap_or(0);
        modern::Mount::dash_clock(kind, (self.dash.0, self.dash.1), ticks, self.grounded)
    }
}

/// The entity type ids the modern movement reads, resolved by registry name from the version's
/// data set (each version numbers its entity types itself).
#[derive(Debug, Clone, Copy)]
struct EntityIds {
    /// Entity types whose screen is a mount screen: horse, donkey, mule, skeleton / zombie
    /// horse, camel, camel husk (`AbstractHorse`).
    horses: [i32; 7],
    /// llama, trader llama (`Llama`).
    llamas: [i32; 2],
    /// nautilus, zombie nautilus (`AbstractNautilus`).
    nautili: [i32; 2],
    /// pig, strider (`ItemSteerable`: no screen; their saddle and boost).
    steered: [i32; 2],
    /// `minecraft:happy_ghast` (no screen; its harness and `STAYS_STILL`).
    happy_ghast: i32,
    /// `minecraft:firework_rocket`.
    firework_rocket: i32,
}

impl EntityIds {
    /// The ids of this version (`-1`: a type the version does not have).
    fn get() -> &'static EntityIds {
        static IDS: std::sync::OnceLock<EntityIds> = std::sync::OnceLock::new();
        IDS.get_or_init(|| {
            let id = |name: &str| super::data::entity_by_name(name).map_or(-1, |t| i32::from(t.id));
            EntityIds {
                horses: [
                    "horse",
                    "donkey",
                    "mule",
                    "skeleton_horse",
                    "zombie_horse",
                    "camel",
                    "camel_husk",
                ]
                .map(id),
                llamas: ["llama", "trader_llama"].map(id),
                nautili: ["nautilus", "zombie_nautilus"].map(id),
                steered: ["pig", "strider"].map(id),
                happy_ghast: id("happy_ghast"),
                firework_rocket: id("firework_rocket"),
            }
        })
    }

    #[cfg(test)]
    fn tuple(&self) -> ([i32; 7], [i32; 2], [i32; 2], i32) {
        (self.horses, self.llamas, self.nautili, self.firework_rocket)
    }

    fn is_mount(&self, ty: i32) -> bool {
        self.horses.contains(&ty)
            || self.llamas.contains(&ty)
            || self.nautili.contains(&ty)
            || self.steered.contains(&ty)
            || ty == self.happy_ghast
    }

    /// The mount and boat types as the entity trackers' motion types (`Config::motion_types`):
    /// their client copies keep the motion a boarding starts from (a boat's only until its next
    /// tick).
    fn motion_types() -> &'static [u16] {
        static TYPES: std::sync::OnceLock<Box<[u16]>> = std::sync::OnceLock::new();
        TYPES.get_or_init(|| {
            let ids = EntityIds::get();
            let mut v: Vec<u16> = ids
                .horses
                .iter()
                .chain(&ids.llamas)
                .chain(&ids.nautili)
                .chain(&ids.steered)
                .chain(std::iter::once(&ids.happy_ghast))
                .filter_map(|&t| u16::try_from(t).ok())
                .collect();
            v.extend(
                (0..=u16::MAX)
                    .map_while(super::data::entity_type)
                    .filter_map(|t| {
                        matches!(vehicle_kind(t.name), Some(VehicleKind::Boat(_))).then_some(t.id)
                    }),
            );
            v.sort_unstable();
            v.into_boxed_slice()
        })
    }
}

/// The level's game time during the entity tick (`ClientLevel.getGameTime`: the server's time,
/// one more per client tick since), from the clock `(server time, player age then)` and the
/// player's age before its tick.
/// A teleport-entity packet's motion and position as absolute values (`calculateAbsolute`:
/// relative flags add to the current motion / position), from the vehicle's `vel` and `pos`.
fn teleport_values(
    t: &super::proto::play::clientbound::EntityTeleport,
    vel: [f64; 3],
    pos: [f64; 3],
) -> ([f64; 3], [f64; 3]) {
    let has = |bit: u32| t.flags.0 & (1 << bit) != 0;
    let delta = [
        if has(5) { vel[0] + t.dx } else { t.dx },
        if has(6) { vel[1] + t.dy } else { t.dy },
        if has(7) { vel[2] + t.dz } else { t.dz },
    ];
    let to = [
        if has(0) { pos[0] + t.x } else { t.x },
        if has(1) { pos[1] + t.y } else { t.y },
        if has(2) { pos[2] + t.z } else { t.z },
    ];
    (delta, to)
}

/// A teleport too far to interpolate (more than 64 blocks).
fn far(a: [f64; 3], b: [f64; 3]) -> bool {
    let d: f64 = (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum();
    d > 4096.0
}

fn level_time(clock: (i64, i32), age: i32) -> i64 {
    clock.0.wrapping_add(i64::from(age.wrapping_sub(clock.1)))
}

/// Mounts remembered at most (nearest first is not known: the oldest are dropped).
const MAX_MOUNTS: usize = 128;

impl Mount {
    /// `canUseSlot(SADDLE)`, `canUseSlot(BODY)` (alive: the entity is still in the level).
    fn slots(&self, ids: &EntityIds) -> (bool, bool) {
        if ids.llamas.contains(&self.ty) {
            (true, true)
        } else if ids.nautili.contains(&self.ty) {
            let ok = !self.baby && self.flags & 4 != 0;
            (ok, ok)
        } else {
            (!self.baby && self.flags & 2 != 0, true)
        }
    }
}

// Entity data indices of the version (read from its real classes).
use super::meta::{
    ATTACHED_TO_TARGET as DATA_ATTACHED_TO_TARGET, BABY as DATA_BABY,
    BOOST_TIME as DATA_BOOST_TIME, CAMEL_DASH as DATA_CAMEL_DASH,
    CAMEL_LAST_POSE as DATA_CAMEL_LAST_POSE, LIVING_FLAGS as DATA_LIVING_FLAGS,
    MOUNT_FLAGS as DATA_MOUNT_FLAGS, PLAYER_MAIN_HAND as DATA_PLAYER_MAIN_HAND, POSE as DATA_POSE,
    SHARED_FLAGS as DATA_SHARED_FLAGS,
};
use super::meta::{NAUTILUS_DASH as DATA_NAUTILUS_DASH, STAYS_STILL as DATA_STAYS_STILL};
/// Rockets spawned near us that may still get attached (a bound against a flood of rockets).
const MAX_PENDING_ROCKETS: usize = 32;

/// The interaction ranges with vanilla's defaults and ranges.
fn range_attributes() -> [modern::Attribute; 2] {
    [
        modern::Attribute::new(4.5, 0.0, 64.0),
        modern::Attribute::new(3.0, 0.0, 64.0),
    ]
}

/// The mining attributes with vanilla's defaults and ranges.
fn mining_attributes() -> [modern::Attribute; 3] {
    [
        modern::Attribute::new(0.0, 0.0, 1024.0),
        modern::Attribute::new(1.0, 0.0, 1024.0),
        modern::Attribute::new(0.2, 0.0, 20.0),
    ]
}

impl std::fmt::Debug for ModernSim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModernSim")
            .field("world", &self.world)
            .field("pos", &self.player.pos)
            .finish_non_exhaustive()
    }
}

/// `Player.canGlide` equipment part: some equipment slot holds a stack that can glide using that
/// slot (`LivingEntity.canGlideUsing`: the `glider` component, `equippable` naming that slot,
/// the next point of damage will not break it).
fn glider_equipped(inv: &ghast_inventory::Inventory) -> bool {
    use super::inv::{Equip, can_glide_using};
    let slots = [
        (inv.held(), Equip::MainHand),
        (inv.offhand(), Equip::Offhand),
        (inv.armor(0), Equip::Head),
        (inv.armor(1), Equip::Chest),
        (inv.armor(2), Equip::Legs),
        (inv.armor(3), Equip::Feet),
    ];
    slots
        .into_iter()
        .any(|(s, slot)| s.is_some_and(|s| can_glide_using(s, slot)))
}

/// A world with `c`. Tests: `GHAST_TEST_SHARED=1` gives every world of the test binary one
/// shared section store, so the whole suite can be replayed with sharing on.
fn new_world(c: ghast_world::WorldConfig) -> super::world::World {
    #[cfg_attr(not(test), allow(unused_mut))]
    let mut w = super::world::World::new(c);
    #[cfg(test)]
    if std::env::var_os("GHAST_TEST_SHARED").is_some() {
        static STORE: std::sync::OnceLock<ghast_world::SharedChunks> = std::sync::OnceLock::new();
        w.set_shared_chunks(Some(STORE.get_or_init(Default::default).clone()));
    }
    w
}

impl ModernSim {
    /// Something in `ext` acts next tick (see [`ModernSim::ext_active`]).
    #[inline]
    fn ext_wanted(&self) -> bool {
        let x = &self.ext;
        x.fall_flying
            || x.glider
            || x.rocket_count() > 0
            || x.spin_attack
            || x.auto_spin_ticks > 0
            || self.movement_attributes
    }

    /// `set_entity_data`, `add_entity`, `remove_entities` for our own entity and attached
    /// rockets (everything else is read only up to the entity id, or the entity type).
    fn own_entity_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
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
                        // Player.DATA_PLAYER_ABSORPTION_ID (after Avatar's two entries).
                        (V::Float(a), 17) if id == self.own.id => {
                            self.absorption = *a;
                            self.absorption_dirty = true;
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
                                mount.set_boost_time(*t);
                            } else if self.parked.is_some_and(|p| p.id == id && p.living)
                                && let Some(m) = &mut self.left_mount
                            {
                                m.set_boost_time(*t);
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

    /// `entity_equipment` of a mount: its saddle slot (slot 7; any item there counts as a saddle,
    /// the item's `equippable` component is not checked); a happy ghast's harness (its body
    /// slot 6, the same way).
    fn mount_equipment(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use super::proto::play::clientbound as cb;
        let mut r = ghast_protocol::Reader::new(&raw.body);
        let id = r.read_varint()?;
        let Some(k) = self.own.mounts.iter().position(|m| m.id == id) else {
            return Ok(());
        };
        let p: cb::EntityEquipment = raw.decode_as()?;
        let steer_slot = if self.own.mounts[k].ty == EntityIds::get().happy_ghast {
            6
        } else {
            7
        };
        for e in &p.equipments {
            if e.slot == steer_slot {
                let saddled = e.item.item_count > 0;
                self.own.mounts[k].saddled = saddled;
                if let Some(Riding::Mount { id: rid, mount, .. }) = &mut self.riding
                    && *rid == id
                {
                    mount.set_saddled(saddled);
                }
            }
        }
        Ok(())
    }

    /// The vehicles-only tracker, started on the first vehicle seen without entity tracking
    /// (from the session's join packets and the loaded columns, like a tracker started late).
    fn vehicle_tracker_mut(&mut self) -> &mut super::entity::Tracker {
        if self.vehicles.is_none() {
            let mut t = super::entity::Tracker::new(
                ghast_entity::Config::default()
                    .with_metadata(false)
                    .with_equipment(false)
                    .with_effects(false)
                    .with_events(false)
                    .with_motion_types(EntityIds::motion_types()),
            );
            self.session.replay(|r| {
                let _ = t.apply(r);
            });
            for (c, _) in self.world.columns().iter() {
                t.mark_column_loaded(c.x, c.z);
            }
            self.vehicles = Some(Box::new(t));
            self.filter_dirty = true;
        }
        self.vehicles.as_mut().unwrap()
    }

    /// `ClientLevel.tickEntities` up to the player: the entities near it that tick before it
    /// (before its root vehicle when riding) tick now, and their pushes act before its tick.
    #[inline(never)]
    fn tick_before_player(&mut self, pose: &mut Pose) {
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
            if entity_bits(e) & (COLLIDES | PUSH_LIVING | PUSH_BOAT) == 0 && self.riding.is_none() {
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

    /// `ClientLevel.tickNonPassenger` of the mount the player left (it ticks after the player):
    /// it slows down and is pushed off the player. Gone with its parking.
    #[cold]
    #[inline(never)]
    fn tick_left_mount(&mut self) {
        if !self.parked.is_some_and(|p| p.living) {
            self.left_mount = None;
            return;
        }
        let Some(m) = &mut self.left_mount else {
            return;
        };
        let p = &self.player;
        let view = self
            .world
            .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        m.set_game_time(level_time(self.piston_clock, p.age));
        m.tick_alone::<Rules, _>(&view, p, &self.ext);
    }

    /// The parked boat ends when the server moved it (its tracked position changed) or it is
    /// gone.
    fn check_parked(&mut self) {
        if let Some(k) = self.parked {
            let now = self
                .vehicle_tracker()
                .and_then(|t| t.get(k.id))
                .map(|e| e.position());
            if now != k.tracked {
                self.parked = None;
            }
        }
    }

    /// The ground flag of the last position packet of entity `id` (false when not tracked).
    fn tracked_on_ground(&self, id: i32) -> bool {
        self.vehicle_tracker()
            .and_then(|t| t.get(id))
            .is_some_and(|e| e.on_ground())
    }

    /// The first passenger of a passenger list is no player (26.3: then nobody steers a boat).
    /// Without the tracker the type is unknown: taken as a player.
    fn front_not_player(&self, passengers: &[i32]) -> bool {
        let Some(&first) = passengers.first() else {
            return false;
        };
        first != self.own.id
            && self
                .vehicle_tracker()
                .and_then(|t| t.get(first))
                .is_some_and(|e| !e.is_player())
    }

    /// A position packet (teleport, relative move, position sync) after the tracker took it:
    /// a running dash clock of an unridden mount, and the vehicle the player rides (a teleport's
    /// motion and ground flag, also of a steered mount, a jump too far to interpolate; the ground
    /// flag of the other packets for one it does not steer).
    #[cold]
    #[inline(never)]
    fn vehicle_moved(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use super::proto::play::clientbound as cb;
        let id = ghast_protocol::Reader::new(&raw.body).read_varint()?;
        let on_ground = self.tracked_on_ground(id);
        if self.own.dash_watch {
            self.own.mount_moved(id, on_ground, self.player.age);
        }
        let teleport = if raw.id == cb::id::ENTITY_TELEPORT {
            Some(raw.decode_as::<cb::EntityTeleport>()?)
        } else {
            None
        };
        let p = &mut self.player;
        match &mut self.riding {
            Some(Riding::Mount { id: v, mount, .. })
                if *v == id && (teleport.is_some() || !mount.controlled()) =>
            {
                // A teleport sets the motion and ground flag of a steered mount too (its
                // position is interpolated); relative moves of it are only the packet base.
                if let Some(t) = &teleport {
                    let (delta, to) = teleport_values(t, mount.vel(), mount.pos());
                    mount.server_teleport(delta, t.on_ground);
                    if far(mount.pos(), to) {
                        mount.server_snap(to, t.yaw, t.pitch);
                        mount.position_passenger(p);
                    }
                } else {
                    mount.server_on_ground(on_ground);
                }
            }
            Some(Riding::Boat { id: v, boat })
                if *v == id && (teleport.is_some() || !boat.controlled()) =>
            {
                if let Some(t) = &teleport {
                    let (delta, to) = teleport_values(t, boat.vel(), boat.pos());
                    boat.server_teleport(delta, t.on_ground);
                    if far(boat.pos(), to) {
                        boat.server_snap(to, t.yaw, t.pitch);
                        boat.position_passenger(p);
                    }
                } else {
                    boat.server_on_ground(on_ground);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The tracker that knows the vehicles: the full one, else the vehicles-only one.
    fn vehicle_tracker(&self) -> Option<&super::entity::Tracker> {
        self.entities.as_ref().or(self.vehicles.as_deref())
    }

    /// `set_passengers` and `move_vehicle` (the server's vehicle correction).
    fn vehicle_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use super::proto::play::clientbound as cb;
        if raw.id == cb::id::VEHICLE_MOVE {
            // handleMoveVehicle: only for the vehicle this client controls; answered at once.
            let reply = match &mut self.riding {
                Some(Riding::Boat { boat, .. }) => {
                    let p: cb::VehicleMove = raw.decode_as()?;
                    Some(boat.server_move([p.x, p.y, p.z], p.yaw, p.pitch))
                }
                Some(Riding::Mount { mount, .. }) => {
                    let p: cb::VehicleMove = raw.decode_as()?;
                    mount.server_move([p.x, p.y, p.z], p.yaw, p.pitch)
                }
                _ => None,
            };
            {
                if let Some(ghast_physics::Packet::MoveVehicle {
                    pos,
                    yaw,
                    pitch,
                    on_ground,
                }) = reply
                {
                    self.reply = Some(Outbound::VehicleMove {
                        pos: Vec3::new(pos[0], pos[1], pos[2]),
                        yaw,
                        pitch,
                        on_ground,
                    });
                }
            }
            return Ok(());
        }
        if let Some(v) = &mut self.vehicles {
            v.apply(raw)?;
        }
        let mut r = ghast_protocol::Reader::new(&raw.body);
        let vehicle = r.read_varint()?;
        let riding_it = self.riding.as_ref().is_some_and(|v| v.id() == vehicle);
        let Some(t) = self.vehicle_tracker() else {
            return Ok(());
        };
        if !riding_it && t.get(vehicle).is_none() {
            return Ok(());
        }
        let p: cb::SetPassengers = raw.decode_as()?;
        let on = p.passengers.contains(&self.own.id);
        if on && !riding_it {
            // startRiding, on a vehicle the client knows (position and rotation as it holds
            // them). A vehicle without modelled physics (living mounts) keeps the walking
            // player, as before.
            let ride = t.get(vehicle).and_then(|e| {
                let kind = super::entity::entity_type(e).and_then(|t| vehicle_kind(t.name))?;
                Some(match kind {
                    VehicleKind::Boat(k) => {
                        let mut b = modern::Boat::new(k, e.position(), e.yaw(), e.pitch());
                        // A motion packet since the boat's last tick (an unridden boat's tick
                        // zeroes it) and the last position packet's ground flag.
                        b.set_watched_state(
                            t.client_motion(vehicle).unwrap_or([0.0; 3]),
                            e.on_ground(),
                        );
                        Riding::Boat {
                            id: vehicle,
                            boat: Box::new(b),
                        }
                    }
                    VehicleKind::Mount(k) => {
                        // The mount the player left, still where it was left: ride it on.
                        let left = self
                            .left_mount
                            .as_ref()
                            .filter(|_| self.parked.is_some_and(|p| p.id == vehicle && p.living))
                            .map(|m| (**m).clone());
                        let fresh = left.is_none();
                        let mut m = left.unwrap_or_else(|| {
                            let mut m = modern::Mount::new(k, e.position(), e.yaw(), e.pitch());
                            // The client copy's own motion and the last position packet's
                            // ground flag: the first ridden tick starts from them.
                            m.set_watched_state(
                                t.client_motion(vehicle).unwrap_or([0.0; 3]),
                                e.on_ground(),
                            );
                            m
                        });
                        m.set_rider_sticks(self.own.sticks.0, self.own.sticks.1);
                        if let Some(f) = self.own.mounts.iter().find(|m| m.id == vehicle) {
                            if fresh {
                                m.set_camel_sitting(f.camel_pose.0);
                                m.set_last_pose_change_tick(f.camel_pose.1);
                            }
                            if fresh {
                                // The entity the client has been ticking: its first tick is
                                // over, a dash cooldown ran on since the server's DASH.
                                let now = self.player.age;
                                if now != f.spawned {
                                    m.mark_ticked();
                                }
                                let (cd, on) = f.dash_now(now);
                                m.set_dash_state(cd, on);
                            }
                            if let Some(b) = f.boost.filter(|_| fresh) {
                                // Boosted before the boarding: the boost has not ticked yet
                                // (a boost that ticked on a mount forgotten since starts over).
                                m.set_boost_time(b);
                            }
                            m.set_saddled(f.saddled);
                            m.set_horse_flags(f.flags);
                            m.set_stays_still(f.stays_still);
                            for a in &f.attrs {
                                let mods: Vec<(ModifierId, f64, u8)> = a
                                    .modifiers
                                    .iter()
                                    .map(|(id, amount, op)| {
                                        (ModifierId::new(id), *amount, *op as u8)
                                    })
                                    .collect();
                                m.apply_attribute(a.name, a.base, &mods);
                            }
                        }
                        // The player's seat among the passengers (only the first one steers).
                        if let Some(k) = p.passengers.iter().position(|&x| x == self.own.id) {
                            m.set_seat(k);
                        }
                        m.set_passenger_count(p.passengers.len());
                        Riding::Mount {
                            id: vehicle,
                            mount: Box::new(m),
                            tracked: Some(e.position()),
                        }
                    }
                    VehicleKind::Cart => Riding::Seat { id: vehicle },
                })
            });
            let front_not_player = self.front_not_player(&p.passengers);
            let ride = ride.map(|mut r| {
                if let Riding::Boat { boat, .. } = &mut r
                    && let Some(k) = p.passengers.iter().position(|&x| x == self.own.id)
                {
                    boat.set_passengers(k, p.passengers.len());
                    boat.set_front_not_player(front_not_player);
                }
                r
            });
            if let Some(ride) = ride {
                self.parked = None;
                self.left_mount = None;
                match &ride {
                    Riding::Boat { boat, .. } => boat.board(&mut self.player),
                    Riding::Seat { .. } => modern::Seat::board(&mut self.player),
                    Riding::Mount { mount, .. } => mount.board(&mut self.player),
                }
                log::debug!("riding {vehicle}");
                // Steered from now on: the vehicle's packets later in this batch find it
                // authoritative (relative moves are only the packet base).
                let steers = match &ride {
                    Riding::Mount { mount, .. } => mount.controlled(),
                    Riding::Boat { boat, .. } => boat.controlled(),
                    Riding::Seat { .. } => false,
                };
                if steers {
                    if let Some(t) = &mut self.entities {
                        t.set_steered(Some(vehicle));
                    }
                    if let Some(v) = &mut self.vehicles {
                        v.set_steered(Some(vehicle));
                    }
                }
                self.riding = Some(ride);
            }
        } else if on {
            // Still on it: the passenger list changed (the player's seat, who steers).
            let front_not_player = self.front_not_player(&p.passengers);
            let k = p.passengers.iter().position(|&x| x == self.own.id);
            match (&mut self.riding, k) {
                (Some(Riding::Mount { mount, .. }), Some(k)) => {
                    mount.set_seat(k);
                    mount.set_passenger_count(p.passengers.len());
                }
                (Some(Riding::Boat { boat, .. }), Some(k)) => {
                    boat.set_passengers(k, p.passengers.len());
                    boat.set_front_not_player(front_not_player);
                }
                _ => {}
            }
        } else if !on && riding_it {
            // Off the vehicle (the server teleports the player afterwards).
            log::debug!("left vehicle {vehicle}");
            for t in [self.entities.as_mut(), self.vehicles.as_deref_mut()]
                .into_iter()
                .flatten()
            {
                t.set_steered(None);
            }
            // The client moved a boat or a controlled mount: it stays where the player left it
            // (no server move follows) until the server moves it.
            let left = match self.riding.take() {
                Some(Riding::Boat { id, boat }) => {
                    Some((id, boat.pos(), boat.bounding_box(), false))
                }
                Some(Riding::Mount { id, mut mount, .. }) => {
                    modern::Mount::dismount(&mut self.ext);
                    // Others still aboard: it is not pushed off the player.
                    mount.set_passenger_count(p.passengers.len());
                    let left = Some((id, mount.pos(), mount.bounding_box(), true));
                    self.left_mount = Some(mount);
                    left
                }
                _ => None,
            };
            if let Some((id, pos, b, living)) = left {
                self.parked = Some(Parked {
                    id,
                    pos,
                    bb: [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
                    tracked: self
                        .vehicle_tracker()
                        .and_then(|t| t.get(id))
                        .map(|e| e.position()),
                    living,
                });
            }
            // The extended tick runs once more (what the ride left in `ext` is read there).
            self.ext_active = true;
        }
        Ok(())
    }

    /// The `use_effects` of the stack in use (`LivingEntity.getUseItem`), set by the engine
    /// each tick from `super::inv::item_use`; the component default without one.
    fn use_effects(&self) -> modern::UseEffects {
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

    /// The inventory-derived inputs of `ext` (see [`Sim::pre_tick`]): kept out of line, they
    /// matter only on jump presses and while rockets are attached.
    #[cold]
    #[inline(never)]
    fn ext_inputs(&mut self, inv: &ghast_inventory::Inventory, controls: Controls) {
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
    fn wet(&self) -> bool {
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

    /// `releaseUsingItem` → `TridentItem.releaseUsing` with riptide: the launch, before the tick,
    /// along the tick's look (the mouse turned before the key handling).
    fn release_use(
        &mut self,
        inv: &ghast_inventory::Inventory,
        (off, id, ticks): (bool, u16, u32),
        look: (f32, f32),
    ) {
        let stack = if off { inv.offhand() } else { inv.held() };
        let Some(s) = stack.filter(|s| i64::from(s.id()) == i64::from(id)) else {
            return;
        };
        let strength = self.riptide[usize::from(off)];
        if ticks < 10 || strength <= 0.0 || super::inv::next_damage_will_break(s) {
            return;
        }
        let (yaw, pitch) = (self.player.yaw, self.player.pitch);
        self.player.yaw = look.0;
        self.player.pitch = look.1;
        if !self.wet() {
            self.player.yaw = yaw;
            self.player.pitch = pitch;
            return;
        }
        let p = &mut self.player;
        let view = self
            .world
            .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        modern::riptide::<Rules, _>(p, &mut self.ext, &view, strength);
        self.ext_active = true;
    }

    /// The pushes of the entities that ticked after the player (`LivingEntity.pushEntities`,
    /// `AbstractBoat.tick`), each with its box after its own tick.
    #[inline(never)]
    fn push_player(&mut self, pose: &mut Pose, before: bool) {
        if !self.entity_push {
            return;
        }
        let p = &self.player;
        let a = &mut self.around;
        a.pushers.clear();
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
        for e in self.entities.iter().flat_map(|t| t.iter()) {
            let t = self.entities.as_ref().unwrap();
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
            // Boats reach 0.2 farther; nothing else can touch the player.
            let m = 0.25;
            if b[3] < p.bb.min_x - m
                || b[0] > p.bb.max_x + m
                || b[4] < p.bb.min_y - m
                || b[1] > p.bb.max_y + m
                || b[5] < p.bb.min_z - m
                || b[2] > p.bb.max_z + m
            {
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
            a.pushers
                .push((seq, modern::Pusher::new(pos, aabb(b), kind), half));
        }
        if a.pushers.is_empty() {
            return;
        }
        a.pushers.sort_by_key(|x| x.0);
        let p = &mut self.player;
        let view = self
            .world
            .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        let mut halves: Vec<(i32, [f64; 2])> = Vec::new();
        for (_, pusher, half) in &a.pushers {
            if let Some(d) = modern::push_by_pair::<Rules, _>(p, &self.ext, &view, pusher)
                && let Some(id) = half
            {
                halves.push((*id, d));
            }
        }
        if let Some(t) = &mut self.entities {
            for (id, d) in halves {
                t.push_motion(id, d);
            }
        }
        pose.motion = Vec3::new(p.vel[0], p.vel[1], p.vel[2]);
    }

    pub(crate) fn new() -> Self {
        ModernSim {
            world: new_world(config()),
            player: modern::PlayerState::new([0.0; 3], 0.0, 0.0),
            packets: ghast_physics::Packets::new(),
            piston_step: false,
            send_due: false,
            updates: BlockUpdates::default(),
            mining: mining_attributes(),
            conduit_power: None,
            ranges: range_attributes(),
            old_pos: [0.0; 3],
            entities: None,
            use_effects: None,
            ext: modern::PlayerExt::default(),
            own: OwnEntity::default(),
            rain_level: 0.0,
            ext_active: false,
            riptide: [0.0; 2],
            around: Around::default(),
            teams: None,
            profile_name: "".into(),
            riding: None,
            vehicles: None,
            parked: None,
            left_mount: None,
            reply: None,
            force_step: ForceStepPosition::Off,
            rec: None,
            movement_attributes: false,
            filter_dirty: false,
            session: SessionPackets::default(),
            gate: modern::LoadGate::waiting(),
            entity_push: true,
            predictions: Default::default(),
            snapped: false,
            server_flags: None,
            absorption: 0.0,
            absorption_dirty: false,
            pistons: super::pistons::Pistons::new(),
            piston_edits: super::pistons::Edits::new(),
            piston_uncertain_at: None,
            piston_clock: (0, 0),
            piston_carry: Vec::new(),
            player_section: None,
            section_moves: Vec::new(),
            section_moves_n: 0,
        }
    }

    /// A sim with options (world contents, entity tracking, Grim step compatibility, movement
    /// recording).
    pub(crate) fn with(opts: &SimOptions) -> Self {
        let mut s = Self::new();
        if let Some(c) = opts.world {
            s.world = new_world(c);
        }
        if let Some(cache) = &opts.shared_chunks {
            s.world.set_shared_chunks(Some(cache.clone()));
        }
        if let Some(p) = opts.record.as_deref() {
            match crate::record::Recorder::create(p) {
                Ok(r) => s.rec = Some(Box::new(r)),
                Err(e) => log::warn!("cannot record to {}: {e}", p.display()),
            }
        }
        s.entities = opts.entities.map(super::entity::Tracker::new);
        s.teams = s.entities.is_some().then(Box::default);
        if let Some(n) = &opts.profile_name {
            s.profile_name = n.as_str().into();
        }
        s.force_step = opts.force_step_position;
        s
    }

    /// Test hook: a world in the vanilla nether (registries as with known packs).
    #[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    pub(crate) fn test_nether() -> Self {
        let mut s = Self::new();
        s.world.apply_registry(
            "minecraft:dimension_type",
            [
                ("minecraft:overworld", None),
                ("minecraft:the_nether", None),
            ]
            .into_iter(),
        );
        s.world.apply_registry(
            "minecraft:worldgen/biome",
            [("minecraft:plains", None)].into_iter(),
        );
        s.world.enter_dimension("minecraft:the_nether", 1, 8);
        s.sync_level();
        s
    }

    /// Test hook: share the world's sections through `cache` (the engine bench).
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1"
    ))]
    // the bench mounts some versions only
    #[allow(dead_code)]
    pub(crate) fn test_share_chunks(&mut self, cache: Option<ghast_world::SharedChunks>) {
        self.world.set_shared_chunks(cache);
    }

    /// Test hook: a world in the vanilla overworld (registries as with known packs).
    #[cfg(test)]
    pub(crate) fn test_overworld() -> Self {
        Self::test_overworld_with(&SimOptions::default())
    }

    /// Test hook: [`ModernSim::test_overworld`] with options (a recording).
    #[cfg(test)]
    pub(crate) fn test_overworld_with(opts: &SimOptions) -> Self {
        let mut s = Self::with(opts);
        s.world.apply_registry(
            "minecraft:dimension_type",
            [("minecraft:overworld", None)].into_iter(),
        );
        s.world.apply_registry(
            "minecraft:worldgen/biome",
            [("minecraft:plains", None)].into_iter(),
        );
        s.world.enter_dimension("minecraft:overworld", 0, 8);
        s.sync_level();
        s
    }

    /// The level facts movement reads, from the world's dimension.
    fn sync_level(&mut self) {
        if let Some(d) = self.world.dimension() {
            self.player.level = modern::LevelInfo {
                min_y: d.kind.min_y,
                height: d.kind.height,
                fast_lava: d.kind.fast_lava,
            };
        }
    }

    fn state(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        self.world.block_state(x, y, z)
    }

    /// `block_update` / `section_blocks_update` while predictions wait
    /// (`ClientLevel.setServerVerifiedBlockState`): a predicted position only remembers the
    /// server's state; the others change at once. The block-update buffer gets every change
    /// the server sent.
    #[cold]
    #[inline(never)]
    fn verified_block_updates(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use super::proto::play::clientbound as cb;
        if raw.id == cb::id::BLOCK_CHANGE {
            let p: cb::BlockChange = raw.decode_as()?;
            self.updates.push(p.location, p.r#type as u32);
            let s = state_from_wire(i64::from(p.r#type));
            if self.predictions.update(p.location, s) {
                log::debug!(
                    "block update {s} for predicted {:?} waits for the ack",
                    p.location
                );
            } else {
                self.world.apply_block_change(&p);
            }
            return Ok(());
        }
        let mut p: cb::MultiBlockChange = raw.decode_as()?;
        let (cx, cy, cz) = (
            p.chunk_coordinates.x,
            p.chunk_coordinates.y,
            p.chunk_coordinates.z,
        );
        let sy = (cy << 12) >> 12;
        let (updates, predictions) = (&mut self.updates, &mut self.predictions);
        p.records.retain(|&r| {
            let local = (r & 0xFFF) as i32;
            let pos = BlockPos::new(
                cx * 16 + ((local >> 8) & 15),
                sy.wrapping_mul(16).wrapping_add(local & 15),
                cz * 16 + ((local >> 4) & 15),
            );
            let state = ((r as u64) >> 12) as u32;
            updates.push(pos, state);
            !predictions.update(pos, state_from_wire(i64::from(state)))
        });
        self.world.apply_multi_block_change(&p);
        Ok(())
    }

    /// `block_changed_ack` (`BlockStatePredictionHandler.endPredictionsUpTo`): every prediction
    /// up to `ack` ends; `ClientLevel.syncBlockState` puts the server's state back and moves the
    /// player to where it was at the prediction when the restored block would hold it.
    #[cold]
    #[inline(never)]
    fn end_predictions(&mut self, ack: i32) {
        let (world, player) = (&mut self.world, &mut self.player);
        let mut snap = None;
        self.predictions.end_up_to(ack, |pos, state, at| {
            // getBlockState of a column that is not loaded is air.
            let now = world
                .block_state(pos.x, pos.y, pos.z)
                .unwrap_or(BlockState::AIR);
            if now == state {
                log::debug!("block_changed_ack {ack}: {pos:?} stays {now}");
                return;
            }
            log::debug!("block_changed_ack {ack}: {pos:?} {now} back to the server's {state}");
            world.set_block_state(pos.x, pos.y, pos.z, state);
            if let Some(at) = at
                && holds_player(state, pos, player)
            {
                // Entity.absSnapTo: the position and the old position, velocity kept.
                player.set_pos(at[0], at[1], at[2]);
                snap = Some(at);
            }
        });
        if let Some(at) = snap {
            self.old_pos = at;
            self.snapped = true;
        }
    }
}

impl ModernSim {
    /// `MultiPlayerGameMode.performUseItemOn` → `BlockItem.place` on the client, when its result
    /// is known exactly ([`crate::sim::predict::PlaceSent`]): the position and the state placed.
    /// `None` when nothing is predicted (also when vanilla places nothing: the player's box is in
    /// the way).
    fn plain_placement(
        &self,
        p: &crate::sim::predict::PlaceSent<'_>,
    ) -> Option<(BlockPos, BlockState)> {
        let at = p.face.offset(p.pos);
        let state = plain_placement_rule(
            p,
            |q| self.world.block_state(q.x, q.y, q.z),
            self.world
                .dimension()
                .map(|d| (d.kind.min_y, d.kind.height))?,
            &ghast_physics::BlockView::world_border(&self.world),
        )?;
        if holds_player(state, at, &self.player) {
            // BlockItem.canPlace: Level.isUnobstructed fails, nothing is placed.
            return None;
        }
        Some((at, state))
    }
}

/// The block part of [`ModernSim::plain_placement`] (without the player's box): the state
/// placed.
fn plain_placement_rule(
    p: &crate::sim::predict::PlaceSent<'_>,
    block_at: impl Fn(BlockPos) -> Option<BlockState>,
    (min_y, height): (i32, i32),
    border: &ghast_physics::WorldBorder,
) -> Option<BlockState> {
    use super::data::{Block, Item};
    use crate::common::GameMode;
    use ghast_data::modern::state_flags as sf;
    // ItemStack.useOn: adventure needs can_place_on; spectators never place.
    if !matches!(p.game_mode, GameMode::Survival | GameMode::Creative) {
        return None;
    }
    let stack = p.held?;
    // A component patch may carry block_state / block_entity_data (BlockItem.updateBlockStateFromTag).
    if stack.components().is_some() {
        return None;
    }
    let block = Item::from_id(u16::try_from(stack.id()).ok()?)?.block()?;
    let state = if block.layout().state_count == 1 {
        block.default_state()
    } else if is_pillar(block) {
        // RotatedPillarBlock.getStateForPlacement: the axis of the clicked face.
        use crate::common::Face;
        let axis = match p.face {
            Face::Down | Face::Up => "y",
            Face::North | Face::South => "z",
            Face::West | Face::East => "x",
        };
        block
            .default_state()
            .with(super::data::Property::Axis, axis)?
    } else {
        return None;
    };
    if !state.phys().has(sf::FULL_CUBE) || not_plain_placement(block.name()) {
        return None;
    }
    // useItemOn: the clicked position inside the world border.
    if !crate::sim::predict::border_contains(border, p.pos) {
        return None;
    }
    // A full collision cube is never replaceable (BlockPlaceContext.replaceClicked is false):
    // the block goes next to it.
    let clicked = block_at(p.pos)?;
    if !clicked.phys().has(sf::FULL_CUBE) {
        return None;
    }
    // useItemOn / useWithoutItem of the clicked block, unless sneaking with an item.
    if !(p.sneaking && p.any_item) && activated_full_cube(clicked.block().name()) {
        return None;
    }
    let at = p.face.offset(p.pos);
    if at.y < min_y || at.y >= min_y + height {
        return None;
    }
    // BlockPlaceContext.canPlace: air and fluids are replaceable by any block item.
    let there = block_at(at)?;
    if !(there.is_air() || matches!(there.block(), Block::WATER | Block::LAVA)) {
        return None;
    }
    Some(state)
}

/// A block whose only property is `axis` (x, y, z): logs, wood, stems, pillars, basalt, hay
/// (vanilla `RotatedPillarBlock`, placed along the clicked face's axis).
fn is_pillar(block: super::data::Block) -> bool {
    let mut props = block.properties();
    props.len() == 1
        && props
            .next()
            .is_some_and(|d| d.property == super::data::Property::Axis && d.values.len() == 3)
}

/// Single-state full-cube blocks whose item places them with logic of its own
/// (oracle: `tests/golden/<version>/place.jsonl.gz`): concrete powder hardens next to water,
/// the game-master block needs operator rights.
fn not_plain_placement(name: &str) -> bool {
    name.ends_with("_concrete_powder") || name == "test_instance_block"
}

/// Full-cube blocks a right click may activate (`useItemOn` / `useWithoutItem` consume the click
/// for a block item, then the item is not used). The menus, note blocks, crafters, respawn
/// anchors and vaults are oracle-proven (`place.jsonl.gz`: every full-cube state clicked on its
/// top and a side); blocks whose answer depends on their block entity (which the oracle's level
/// does not have: jukebox records, chiseled bookshelf books, spawners, beehives, operator
/// blocks) are listed without proof and never predicted.
fn activated_full_cube(name: &str) -> bool {
    const LIST: &[&str] = &[
        // Oracle-proven.
        "barrel",
        "beacon",
        "blast_furnace",
        "cartography_table",
        "chiseled_bookshelf",
        "crafter",
        "crafting_table",
        "dispenser",
        "dropper",
        "furnace",
        "loom",
        "note_block",
        "respawn_anchor",
        "smithing_table",
        "smoker",
        "vault",
        // Block entities the answer may read.
        "bee_nest",
        "beehive",
        "chain_command_block",
        "command_block",
        "creaking_heart",
        "jigsaw",
        "jukebox",
        "repeating_command_block",
        "sculk_catalyst",
        "spawner",
        "structure_block",
        "test_block",
        "test_instance_block",
        "trial_spawner",
    ];
    name.ends_with("shulker_box") || LIST.contains(&name)
}

/// What a broken block leaves (`FluidState.createLegacyBlock` of its fluid): a waterlogged
/// block (and kelp, seagrass, bubble columns) leaves a water source, anything else air.
fn fluid_left_behind(old: BlockState) -> BlockState {
    use super::data::Block;
    // The fluid byte's kind bits: 1 water, 2 lava. A block that holds a fluid holds a source.
    match old.phys().fluid() >> 6 {
        1 => Block::WATER.default_state(),
        2 => Block::LAVA.default_state(),
        _ => BlockState::AIR,
    }
}

/// A wire block state id as the world stores it (unknown ids read as air).
fn state_from_wire(v: i64) -> BlockState {
    u16::try_from(v)
        .ok()
        .and_then(BlockState::from_id)
        .unwrap_or(BlockState::AIR)
}

/// `Entity.isColliding(pos, state)`: the state's collision shape at `pos` for the player's
/// context (model offsets, scaffolding, powder snow) overlaps the player's box.
fn holds_player(state: BlockState, pos: BlockPos, p: &modern::PlayerState) -> bool {
    let b = &p.bb;
    modern::state_collides::<Rules>(
        state,
        [pos.x, pos.y, pos.z],
        [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
        &modern::CollisionContext {
            feet_y: p.pos[1],
            descending: p.shift(),
            fall_distance: p.fall_distance,
            walks_on_powder_snow: p.leather_boots,
        },
    )
}

/// The union of a shape's boxes as a ray box (block-local).
fn outline_box(s: BlockState) -> Option<[f64; 6]> {
    let shape = s.outline_shape();
    if shape.empty {
        return None;
    }
    union(shape.boxes)
}

impl WorldView for ModernSim {
    fn collisions(&self) -> (bool, bool) {
        (
            self.player.horizontal_collision,
            self.player.vertical_collision,
        )
    }

    fn piston_uncertain(&self) -> bool {
        self.piston_uncertain_at == Some(self.player.age)
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.is_column_loaded(chunk_x, chunk_z)
    }

    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.state(x, y, z).map(|s| u32::from(s.id()))
    }

    fn entities(&self) -> Option<&ghast_entity::Entities> {
        self.entities.as_deref()
    }

    fn loaded_columns(&self) -> usize {
        self.world.columns().len()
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
            activates: activates_1_16(s.block().name()),
        })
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
            }
            cb::id::LOGIN => {
                self.riding = None;
                self.parked = None;
                if self.vehicles.take().is_some() {
                    self.filter_dirty = true;
                }
                self.own.id = raw.decode_as::<cb::Login>()?.entity_id;
                // A new play phase: a new client scoreboard.
                if let Some(t) = &mut self.teams {
                    t.clear();
                }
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
        if self.rec.is_some() {
            self.record_vehicle_packet(raw);
        }
        if raw.id == cb::id::ENTITY_VELOCITY && self.riding.is_some() {
            self.vehicle_motion(raw)?;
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
                self.prune_pistons();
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
                self.prune_pistons();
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
                self.prune_pistons();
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
            self.prune_pistons();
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
        // FireworkRocketItem.use: SUCCESS (the server spawns the boosting rocket) only while
        // gliding; otherwise PASS.
        // TridentItem.use: with riptide only in water or rain (else FAIL: no use state).
        if self.riptide[usize::from(off_hand)] > 0.0
            && super::inv::item_name(stack.id()) == Some("trident")
        {
            held.usable = held.usable && self.wet();
        }
        held.swing_on_use =
            self.ext.fall_flying && super::inv::item_name(stack.id()) == Some("firework_rocket");
        held
    }

    fn pre_tick(&mut self, inv: &ghast_inventory::Inventory, t: &crate::sim::PreTick) -> bool {
        if t.controls.jump || self.ext.rocket_count() > 0 {
            self.ext_inputs(inv, t.controls);
        }
        if let Some(released) = t.released {
            self.release_use(inv, released, t.look);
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
        if let Some(t) = &mut self.entities {
            *t = super::entity::Tracker::new(t.config());
        }
        self.reset_player();
    }

    fn reset_player(&mut self) {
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
        // A new player entity: its piston move budget starts over.
        self.pistons.reset_player();
        self.piston_uncertain_at = None;
        self.sync_level();
    }

    fn respawn_player(&mut self, keep: u8) {
        // ClientPacketListener.handleRespawn: KEEP_ATTRIBUTE_MODIFIERS (1) keeps the attributes,
        // KEEP_ENTITY_DATA (2) the last sent input and sprinting.
        let old = self.player;
        let old_mining = self.mining;
        let old_ranges = self.ranges;
        let old_moves = (self.ext.attributes, self.movement_attributes);
        let old_flags = (self.server_flags, self.absorption);
        self.reset_player();
        if keep & 1 != 0 {
            self.player.attributes = old.attributes;
            (self.ext.attributes, self.movement_attributes) = old_moves;
            self.ext_active |= self.movement_attributes;
            self.mining = old_mining;
            self.ranges = old_ranges;
        }
        if keep & 2 != 0 {
            self.player.sent.input = old.sent.input;
            self.player.sent.sprinting = old.sent.sprinting;
            (self.server_flags, self.absorption) = old_flags;
            self.absorption_dirty = true;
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
        let _reply = self.player.apply_teleport(
            [t.x, t.y, t.z],
            [t.delta.x, t.delta.y, t.delta.z],
            t.yaw,
            t.pitch,
            t.relative,
        );
        if let Some(r) = &mut self.rec {
            r.teleport_modern(
                [t.x, t.y, t.z],
                [t.delta.x, t.delta.y, t.delta.z],
                t.yaw,
                t.pitch,
                t.relative as i32,
                t.teleport_id.unwrap_or(0),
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
            p.apply_velocity([p.vel[0] + v.x, p.vel[1] + v.y, p.vel[2] + v.z]);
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
            // The engine's (the attack strength), not movement.
            if a.name == "attack_speed" {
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
                let d = modern::MovementAttributes::default();
                let x = &self.ext.attributes;
                self.movement_attributes = x.friction_modifier.value()
                    != d.friction_modifier.value()
                    || x.air_drag_modifier.value() != d.air_drag_modifier.value()
                    || x.bounciness.value() != d.bounciness.value();
                self.ext_active |= self.movement_attributes;
            } else if let Some(i) = mining {
                self.mining[i].apply_packet(a.base, &mods);
            } else if let Some(i) = range {
                self.ranges[i].apply_packet(a.base, &mods);
            } else if let Some(kind) = AttributeKind::from_name(a.name) {
                self.player.apply_attribute(kind, a.base, &mods);
            }
        }
    }

    fn status_effects(&mut self, effects: &std::collections::BTreeMap<i8, i8>) {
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

    fn modern_player(&self) -> Option<&modern::PlayerState> {
        Some(&self.player)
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
        if super::super::attack_knockback_applies(knockback, p.sprinting, sprint_bonus) {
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
        self.world
            .packet_ids()
            .chain(own)
            .chain(boats.iter().copied())
            .chain(saddles.iter().copied())
            .collect()
    }

    fn take_reply(&mut self) -> Option<Outbound> {
        self.reply.take()
    }

    fn take_filter_dirty(&mut self) -> bool {
        std::mem::take(&mut self.filter_dirty)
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
            Riding::Boat { id, boat } => {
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
                    .collect()
            })
            .unwrap_or_default()
    }

    fn pick_margin(&self, e: &ghast_entity::Entity) -> Option<f32> {
        let t = self.entities.as_ref()?;
        t.pickable(e).then(|| super::entity::pick_radius(e))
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

    fn entity_event(&mut self, entity_id: i32, status: i8) {
        // 26.3 AbstractBoat.handleEntityEvent: BOAT_SINK (71) / BOAT_LAUNCH (72) move the boat
        // the client simulates (no earlier server sends these numbers).
        if let (71 | 72, Some(Riding::Boat { id, boat })) = (status, &mut self.riding)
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
        if tracking {
            self.track_player_section();
        }
        self.check_parked();
        if self.left_mount.is_some() {
            self.tick_left_mount();
        }
        if std::mem::take(&mut self.around.player_ticked)
            && (self.entities.is_some() || self.parked.is_some())
        {
            self.push_player(pose, false);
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

    fn place_sent(&mut self, p: &crate::sim::predict::PlaceSent<'_>) -> bool {
        let Some((at, state)) = self.plain_placement(p) else {
            return false;
        };
        // BlockItem.place: ClientLevel.setBlock while predicting keeps the server's state.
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
        if let Some(Riding::Boat { id, boat }) = &mut self.riding {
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
        } else {
            self.around.boxes.clear();
        }
        let p = &mut self.player;
        let view = self
            .world
            .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        self.around.player_ticked = true;
        if !self.around.boxes.is_empty() {
            // Entities to collide with: the extended tick with them (tick_in).
            let around = modern::Surroundings::new().with_entities(&self.around.boxes);
            modern::tick_in::<Rules, _>(
                p,
                &mut self.ext,
                &around,
                &input,
                &view,
                &mut self.packets,
            );
            self.ext_active = self.ext_wanted();
        } else if self.ext_active {
            modern::tick_ext::<Rules, _>(p, &mut self.ext, &input, &view, &mut self.packets);
            self.ext_active = self.ext_wanted();
        } else {
            // Nothing of the extension state can act (no glide, no glider to start one, no
            // rocket): the plain tick, which is tick_ext with a default state, folded.
            modern::tick::<Rules, _>(p, &input, &view, &mut self.packets);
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
    /// [`Sim::hand_items`] after the item ids in the hands changed (out of the plain tick).
    #[cold]
    #[inline(never)]
    fn hands_changed(&mut self, hands: [Option<i32>; 2]) {
        self.own.hands = hands;
        if self.rec.is_some() {
            self.record_hands();
        }
        let [main, off] = hands;
        // Player.isHolding of the sticks a pig / strider follows.
        static STICKS: std::sync::OnceLock<[Option<i32>; 2]> = std::sync::OnceLock::new();
        let [carrot, fungus] = *STICKS.get_or_init(|| {
            ["carrot_on_a_stick", "warped_fungus_on_a_stick"]
                .map(|n| super::data::Item::from_name(n).map(|i| i32::from(i.id())))
        });
        let holds = |s: Option<i32>| s.is_some() && (main == s || off == s);
        let sticks = (holds(carrot), holds(fungus));
        if sticks == self.own.sticks {
            return;
        }
        self.own.sticks = sticks;
        if let Some(Riding::Mount { mount, .. }) = &mut self.riding {
            mount.set_rider_sticks(sticks.0, sticks.1);
        }
    }
}

impl ModernSim {
    /// Recording: a clientbound entity packet of a vehicle (a mount or boat whose spawn the
    /// recording has) as an `entity_packet` event, with our entity id and the oracle's (1)
    /// swapped; `move_vehicle` while riding.
    #[cold]
    #[inline(never)]
    fn record_vehicle_packet(&mut self, raw: &RawPacket) {
        use super::proto::play::clientbound as cb;
        let Some(r) = self.rec.as_deref_mut() else {
            return;
        };
        let name = match raw.id {
            cb::id::SPAWN_ENTITY => "add_entity",
            cb::id::ENTITY_VELOCITY => "set_entity_motion",
            cb::id::REL_ENTITY_MOVE => "move_entity_pos",
            cb::id::ENTITY_MOVE_LOOK => "move_entity_pos_rot",
            cb::id::ENTITY_LOOK => "move_entity_rot",
            cb::id::SYNC_ENTITY_POSITION => "entity_position_sync",
            cb::id::ENTITY_TELEPORT => "teleport_entity",
            cb::id::ENTITY_HEAD_ROTATION => "rotate_head",
            cb::id::ENTITY_METADATA => "set_entity_data",
            cb::id::ENTITY_EQUIPMENT => "set_equipment",
            cb::id::ENTITY_UPDATE_ATTRIBUTES => "update_attributes",
            cb::id::ENTITY_DESTROY => "remove_entities",
            cb::id::SET_PASSENGERS => "set_passengers",
            cb::id::VEHICLE_MOVE => "move_vehicle",
            cb::id::UPDATE_TIME => {
                if let Ok(p) = raw.decode_as::<cb::UpdateTime>() {
                    r.game_time(p.age);
                }
                return;
            }
            _ => return,
        };
        let own = self.own.id;
        let swap = |id: i32| match id {
            _ if id == own => 1,
            1 => own,
            _ => id,
        };
        let mut rd = ghast_protocol::Reader::new(&raw.body);
        let mut out = bytes::BytesMut::new();
        use ghast_protocol::codec::McWrite as _;
        match raw.id {
            cb::id::VEHICLE_MOVE => {
                if self.riding.is_none() {
                    return;
                }
                r.entity_packet(name, &raw.body);
                return;
            }
            cb::id::ENTITY_DESTROY | cb::id::SET_PASSENGERS => {
                // A vehicle id first (set_passengers), then a varint list of ids.
                let mut ids = Vec::new();
                let head = if raw.id == cb::id::SET_PASSENGERS {
                    let Ok(v) = rd.read_varint() else { return };
                    Some(v)
                } else {
                    None
                };
                let Ok(n) = rd.read_varint() else { return };
                for _ in 0..n.clamp(0, 1024) {
                    let Ok(id) = rd.read_varint() else { return };
                    ids.push(id);
                }
                let known = match head {
                    Some(v) => r.vehicles.contains(&v),
                    None => ids.iter().any(|i| r.vehicles.contains(i)),
                };
                if !known {
                    return;
                }
                if head.is_none() {
                    r.vehicles.retain(|v| !ids.contains(v));
                }
                if let Some(v) = head {
                    out.put_varint(swap(v));
                }
                out.put_varint(n);
                for id in ids {
                    out.put_varint(swap(id));
                }
            }
            _ => {
                let Ok(id) = rd.read_varint() else { return };
                let rest = &raw.body[raw.body.len() - rd.remaining()..];
                if raw.id == cb::id::SPAWN_ENTITY {
                    // A vehicle type (uuid, then the type).
                    let rest_bytes = raw.body.slice(raw.body.len() - rest.len()..);
                    let mut t = ghast_protocol::Reader::new(&rest_bytes);
                    let ty = t.skip(16).ok().and_then(|()| t.read_varint().ok());
                    let vehicle = ty
                        .and_then(|t| u16::try_from(t).ok())
                        .and_then(super::data::entity_type)
                        .and_then(|t| vehicle_kind(t.name))
                        .is_some_and(|k| matches!(k, VehicleKind::Boat(_) | VehicleKind::Mount(_)));
                    if !vehicle {
                        return;
                    }
                    if !r.vehicles.contains(&id) {
                        r.vehicles.push(id);
                    }
                } else if !r.vehicles.contains(&id) {
                    return;
                }
                out.put_varint(swap(id));
                out.extend_from_slice(rest);
            }
        }
        r.entity_packet(name, &out);
        if raw.id == cb::id::SPAWN_ENTITY {
            self.record_hands();
        }
    }

    /// `set_entity_motion` of the vehicle the player rides (`lerpMotion` sets the motion of a
    /// mount or boat the player steers too: there is no authority check).
    #[cold]
    #[inline(never)]
    fn vehicle_motion(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use super::proto::play::clientbound as cb;
        let p: cb::EntityVelocity = raw.decode_as()?;
        let v = p.velocity.to_vec3();
        match &mut self.riding {
            Some(Riding::Mount { id, mount, .. }) if *id == p.entity_id => mount.server_motion(v),
            Some(Riding::Boat { id, boat }) if *id == p.entity_id => boat.server_motion(v),
            _ => {}
        }
        Ok(())
    }

    /// Recording: a tick riding a mount or boat (representable when the recording has the
    /// vehicle's spawn and packets).
    #[cold]
    #[inline(never)]
    fn record_riding_tick(&mut self, input: &ghast_physics::TickInput) {
        let id = self.riding.as_ref().map(Riding::id);
        let known = self
            .rec
            .as_deref()
            .is_some_and(|r| id.is_some_and(|i| r.vehicles.contains(&i)));
        let note =
            (!known).then_some("riding a vehicle spawned before the recording: not representable");
        self.record_tick(input, note);
    }

    /// Recording: the items in the hands (what steers a pig or strider).
    #[cold]
    #[inline(never)]
    fn record_hands(&mut self) {
        let Some(r) = self.rec.as_deref_mut() else {
            return;
        };
        let name = |id: Option<i32>| {
            id.and_then(|i| u16::try_from(i).ok())
                .and_then(super::data::Item::from_id)
                .map(super::data::Item::name)
        };
        r.hands(name(self.own.hands[0]), name(self.own.hands[1]));
    }

    /// `block_action`: a piston's block event runs the client's piston (the block at the
    /// position handles it; the client's shape updates of its writes are in the edits).
    #[cold]
    #[inline(never)]
    fn block_action(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use super::proto::play::clientbound as cb;
        let p: cb::BlockAction = raw.decode_as()?;
        self.piston_edits.clear();
        let level = self.player.level;
        self.pistons.block_event(
            &self.world,
            &level,
            [p.location.x, p.location.y, p.location.z],
            p.byte1,
            p.byte2,
            &mut self.piston_edits,
        );
        if self.pistons.take_unmodelled() {
            self.piston_uncertain_at = Some(self.player.age);
        }
        self.apply_piston_edits();
        Ok(())
    }

    /// The block-entity half of the client tick (after every entity): the moving blocks advance
    /// and push the player and the other entities the client level holds (the client moves its
    /// copies itself; they interpolate on toward the server's positions from there).
    #[cold]
    #[inline(never)]
    fn tick_piston_phase(&mut self, pose: &mut Pose) {
        use super::pistons as pm;
        if self.riding.is_some() {
            // The vehicle and the player on it are pushed too: not modelled here.
            let p = self.player.bb;
            if self.pistons.touches(&p) {
                self.piston_uncertain_at = Some(self.player.age);
            }
            self.piston_edits.clear();
            let level = self.player.level;
            self.pistons.tick_blocks(
                &self.world,
                &level,
                self.game_time(),
                &mut self.piston_edits,
            );
            if self.pistons.take_unmodelled() {
                self.piston_uncertain_at = Some(self.player.age);
            }
            self.apply_piston_edits();
            return;
        }
        // (search order: section, then entry; id, the entity)
        type Key = ((i32, u64), (u64, u64));
        let mut others: Vec<(Key, i32, pm::PistonEntity)> = Vec::new();
        let mut unmodelled = false;
        // The boat we left: its client copy is ours (with or without the tracker: the player
        // collides with it and it pushes the player either way), not moved here.
        if let Some(k) = self.parked.as_ref() {
            unmodelled |= self.pistons.touches(&aabb(k.bb));
        }
        if let Some(t) = self.entities.as_ref() {
            let me = self.own.id;
            for e in t.iter() {
                let id = e.id();
                if id == me {
                    continue;
                }
                let Some((pos, b)) = entity_box(e) else {
                    continue;
                };
                let bb = aabb(b);
                if self.parked.as_ref().is_some_and(|k| k.id == id) {
                    // The boat we left: its client copy is ours, not the tracker's.
                    unmodelled |= self.pistons.touches(&bb);
                    continue;
                }
                let Some(ty) = super::entity::entity_type(e) else {
                    continue;
                };
                let player = e.is_player();
                let facts = if player {
                    Some(pm::EntityFacts {
                        step_height: 0.6,
                        ignored: false,
                        pushable: true,
                        collidable: false,
                        attached: false,
                        living: true,
                    })
                } else {
                    pm::entity_facts(ty.name)
                };
                let Some(f) = facts else {
                    continue;
                };
                let alive = super::entity::alive(e);
                let spectator = t.is_spectator(e);
                // ArmorStand: a marker is ignored (flags byte 0x10).
                let marker = ty.name == "armor_stand"
                    && ty
                        .flags_meta
                        .and_then(|k| e.metadata().byte(k))
                        .is_some_and(|fl| fl & 0x10 != 0);
                if e.vehicle().is_some() || !e.passengers().is_empty() {
                    // Riders and their vehicles move together: not modelled.
                    unmodelled |= self.pistons.touches(&bb);
                }
                let climbing = f.living
                    && modern::on_climbable::<Rules, _>(
                        &{
                            let mut q = modern::PlayerState::new(pos, 0.0, 0.0);
                            q.level = self.player.level;
                            q
                        },
                        &self.world,
                    );
                let w = f64::from(e.size().map_or(0.0, |s| s.0) / 2.0);
                let h = f64::from(e.size().map_or(0.0, |s| s.1));
                let shulker = ty.name == "shulker";
                let local = if shulker {
                    ghast_physics::math::Aabb::new(-0.5, 0.0, -0.5, 0.5, 1.0, 0.5)
                } else {
                    ghast_physics::math::Aabb::new(-w, 0.0, -w, w, h, w)
                };
                let carry = self
                    .piston_carry
                    .iter()
                    .find(|c| c.0 == id)
                    .map_or_else(Default::default, |c| c.1);
                let vehicle = ty.name.ends_with("_boat")
                    || ty.name.ends_with("_raft")
                    || ty.name.ends_with("minecart");
                let pe = pm::PistonEntity {
                    bb,
                    pos,
                    local,
                    snaps: shulker && e.vehicle().is_none(),
                    on_ground: e.on_ground(),
                    supported_by: None,
                    step_height: f.step_height,
                    moved: !spectator && !f.ignored && !marker && !f.attached,
                    normal: !f.ignored && !marker,
                    collidable: alive && f.collidable,
                    pushable: f.pushable && alive && !spectator && !climbing,
                    hits_pushable: vehicle,
                    carry,
                    resectioned: false,
                };
                let sec = section_order(pos);
                let entry = self
                    .section_moves
                    .iter()
                    .find(|m| m.0 == id && m.1 == sec)
                    .map_or((t.tick_seq(id).unwrap_or(u64::MAX), 0), |m| m.2);
                others.push(((sec, entry), id, pe));
            }
        }
        // getEntities walks sections by x, then z / y, each in the order its entities entered
        // it (taken here as the order they started ticking; the player when it entered its
        // section).
        others.sort_by_key(|c| c.0);
        let me = (
            section_order(self.player.pos),
            self.player_section.map_or((0, 0), |s| s.1),
        );
        let rank = others.iter().filter(|c| c.0 < me).count();
        let mut list: Vec<pm::PistonEntity> = others.iter().map(|c| c.2).collect();
        let around = modern::Surroundings::new();
        self.piston_edits.clear();
        let view = self.world.view(
            self.player.pos[0].floor() as i32,
            self.player.pos[2].floor() as i32,
        );
        let time = self.game_time();
        self.pistons.tick_after_entities_among(
            &mut self.player,
            &mut self.ext,
            &around,
            &mut list,
            pm::PlayerPlace { rank },
            &view,
            time,
            &mut self.piston_edits,
        );
        // The client's own moves of its entity copies.
        if let Some(t) = self.entities.as_mut() {
            for ((_, id, before), after) in others.iter().zip(&list) {
                if after.carry != before.carry {
                    match self.piston_carry.iter_mut().find(|c| c.0 == *id) {
                        Some(c) => c.1 = after.carry,
                        None => self.piston_carry.push((*id, after.carry)),
                    }
                }
                if after.pos != before.pos || after.on_ground != before.on_ground {
                    t.client_pushed(*id, after.pos, after.on_ground);
                    let sec = section_order(after.pos);
                    if after.resectioned {
                        self.section_moves_n += 1;
                        let at = (t.next_tick_seq(), self.section_moves_n);
                        self.section_moves.retain(|m| m.0 != *id);
                        self.section_moves.push((*id, sec, at));
                    }
                }
            }
            if self.piston_carry.len() > 64 {
                self.piston_carry.retain(|c| t.get(c.0).is_some());
            }
            if self.section_moves.len() > 64 {
                self.section_moves.retain(|m| {
                    t.get(m.0)
                        .is_some_and(|e| section_order(e.position()) == m.1)
                });
            }
        }
        // The player's own section after the pushes (re-entered when a push took it out, even
        // back into the same one).
        let left = self.pistons.take_player_resectioned();
        if let (Some((s, _)), Some(t)) = (self.player_section, self.entities.as_ref()) {
            let k = section_order(self.player.pos);
            if k != s || left {
                self.section_moves_n += 1;
                self.player_section = Some((k, (t.next_tick_seq(), self.section_moves_n)));
            }
        }
        if unmodelled | self.pistons.take_unmodelled() {
            self.piston_uncertain_at = Some(self.player.age);
        }
        self.apply_piston_edits();
        if <Rules as modern::Rules>::SEND_AFTER_ENTITIES && std::mem::take(&mut self.piston_step) {
            // 26.3 Minecraft.tick: LocalPlayer.sendChanges after tickBlockEntities, with the
            // pose the moving blocks left.
            self.packets.clear();
            super::pistons::send_after_pistons(&mut self.player, &mut self.packets);
            if self.force_step != ForceStepPosition::Off {
                force_modern_position(&mut self.packets, &mut self.player, self.force_step);
            }
            self.send_due = true;
        }
        sync_pose_26(pose, &self.player);
    }

    /// With entity tracking: the player's entity section and when it entered it (sections list
    /// their entities in the order they entered them).
    #[inline(never)]
    fn track_player_section(&mut self) {
        let Some(t) = self.entities.as_ref() else {
            return;
        };
        let k = section_order(self.player.pos);
        match self.player_section {
            None => self.player_section = Some((k, (0, 0))),
            Some((s, _)) if s != k => {
                self.section_moves_n += 1;
                self.player_section = Some((k, (t.next_tick_seq(), self.section_moves_n)));
            }
            _ => {}
        }
    }

    /// The game time of this tick's block-entity phase (after the player's tick).
    fn game_time(&self) -> i64 {
        let (t, age) = self.piston_clock;
        t.wrapping_add(i64::from(self.player.age.wrapping_sub(age).wrapping_sub(1)))
    }

    /// The player's step while blocks move: its tick among the moving blocks' shapes (the
    /// moving blocks tick after every entity, [`ModernSim::tick_piston_phase`]).
    #[cold]
    #[inline(never)]
    fn step_among_pistons(
        &mut self,
        pose: &mut Pose,
        input: &ghast_physics::TickInput,
        entity_id: i32,
        out: &mut Vec<Outbound>,
    ) {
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
        } else {
            self.around.boxes.clear();
        }
        let p = &mut self.player;
        let view = self
            .world
            .view(p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        self.around.player_ticked = true;
        let around = modern::Surroundings::new().with_entities(&self.around.boxes);
        super::pistons::tick_player_among_pistons(
            p,
            &mut self.ext,
            &around,
            input,
            &view,
            &self.pistons,
            &mut self.packets,
        );
        // 26.3: the packets come after the block-entity phase (`send_changes`)
        self.piston_step = <Rules as modern::Rules>::SEND_AFTER_ENTITIES;
        self.ext_active = self.ext_wanted();
        if self.force_step != ForceStepPosition::Off {
            force_modern_position(&mut self.packets, &mut self.player, self.force_step);
        }
        if self.rec.is_some() {
            self.record_tick(input, Some("moving pistons not representable"));
        }
        push_packets(&self.packets, entity_id, out);
        sync_pose_26(pose, &self.player);
    }

    /// Writes the pistons' world changes into the chunk store.
    fn apply_piston_edits(&mut self) {
        for &([x, y, z], s) in &self.piston_edits {
            if self.world.set_block_state(x, y, z, s) {
                self.updates.push(BlockPos::new(x, y, z), u32::from(s.id()));
            }
        }
    }

    /// After a packet changed blocks: a moving block whose block is no longer a moving-piston
    /// block has lost its block entity.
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
                .is_some_and(|s| s.block() == super::data::Block::MOVING_PISTON)
        });
    }

    /// Recording: the setup at the first movement step, then the columns around the player.
    #[cold]
    fn record_start(&mut self) {
        let Some(r) = self.rec.as_deref_mut() else {
            return;
        };
        if !r.started() {
            r.start_modern(&self.player, super::GAME.name(), |id| {
                super::data::BlockState::from_id(u16::try_from(id).ok()?).map(|s| s.to_string())
            });
        }
        let w = &self.world;
        r.observe(self.player.pos, |x, y, z| {
            w.is_column_loaded(x >> 4, z >> 4)
                .then(|| w.block_state(x, y, z).map_or(0, |s| u32::from(s.id())))
        });
    }

    /// Recording: this movement step's input and ghast's result.
    #[cold]
    fn record_tick(&mut self, input: &ghast_physics::TickInput, note: Option<&'static str>) {
        let Some(r) = self.rec.as_deref_mut() else {
            return;
        };
        if let Some(n) = note {
            r.note_once(n);
        }
        r.tick(
            input,
            &crate::record::state_modern(&self.player),
            &self.packets,
        );
    }
}

/// Grim compatibility (see [`ForceStepPosition`]): the tick's movement packet carries no
/// position although the feet height changed since the last sent position (a landing, a bounce
/// or a step-up under the resend threshold): it gets the position, and the sent bookkeeping
/// follows.
#[cold]
#[inline(never)]
fn force_modern_position(
    packets: &mut ghast_physics::Packets,
    p: &mut modern::PlayerState,
    mode: ForceStepPosition,
) {
    use ghast_physics::Packet as P;
    let cur = p.pos;
    if cur[1] == p.sent.pos[1] {
        return;
    }
    let Some(&P::Move {
        pos: None,
        look,
        on_ground,
        horizontal_collision,
    }) = packets
        .as_slice()
        .iter()
        .rev()
        .find(|q| matches!(q, P::Move { .. }))
    else {
        return;
    };
    if mode == ForceStepPosition::StepUpOnly && !(on_ground && cur[1] > p.sent.pos[1]) {
        return;
    }
    let mut out = ghast_physics::Packets::new();
    for q in packets.as_slice() {
        out.push(match *q {
            P::Move { pos: None, .. } => P::Move {
                pos: Some(cur),
                look,
                on_ground,
                horizontal_collision,
            },
            other => other,
        });
    }
    *packets = out;
    p.sent.pos = cur;
    p.sent.position_reminder = 0;
}

fn sync_pose_26(pose: &mut Pose, p: &modern::PlayerState) {
    pose.pos = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
    pose.motion = Vec3::new(p.vel[0], p.vel[1], p.vel[2]);
    pose.yaw = p.yaw;
    pose.pitch = p.pitch;
    pose.on_ground = p.on_ground;
    pose.flying = p.abilities.flying;
    pose.sneaking = p.shift();
    pose.sprinting = p.sprinting;
}

/// [`held_item_facts`] of this version's data set.
pub(crate) fn held_item_facts(id: u16, count: u8, efficiency: u8) -> HeldItem {
    let item = super::data::Item::from_id(id);
    let name = item.map_or("", super::data::Item::name);
    let food = item.and_then(super::data::Item::food);
    HeldItem {
        id,
        count,
        efficiency,
        places_block: item.is_some_and(|i| i.block().is_some()),
        usable: food.is_some()
            || matches!(
                name,
                "potion"
                    | "milk_bucket"
                    | "honey_bottle"
                    | "bow"
                    | "crossbow"
                    | "shield"
                    | "trident"
                    | "spyglass"
                    | "goat_horn"
            ),
        food: food.is_some(),
        always_edible: food.is_some_and(|f| f.can_always_eat),
        // The modern destroy progress reads the item itself.
        tool_speed: None,
        modern_item: item.map(|_| id),
        swing_on_use: false,
        equips: false,
        equip_swings: false,
        // `Item.canDestroyBlock`: a tool component that cannot destroy blocks in creative
        // (swords, the trident, the mace, spears).
        creative_keeps_blocks: item
            .and_then(super::data::Item::tool)
            .is_some_and(|t| !t.can_destroy_blocks_in_creative),
        use_succeeds: false,
    }
}

/// `BlockBehaviour.getDestroyProgress` of this version (oracle-verified in its `data::dig`).
pub(crate) fn dig_progress(
    m: &crate::hands::ModernDig,
    held: Option<&HeldItem>,
    f: crate::hands::DigFactors,
) -> f32 {
    use super::data::{BlockState, Item, dig};
    let Some(state) = BlockState::from_id(m.state) else {
        return 0.0;
    };
    let item = held.and_then(|h| h.modern_item).and_then(Item::from_id);
    let c = dig::DigConditions {
        mining_efficiency: m.mining_efficiency,
        block_break_speed: m.block_break_speed,
        submerged_mining_speed: m.submerged_mining_speed,
        haste: (f.haste > 0).then(|| i32::from(f.haste) - 1),
        conduit_power: m.conduit_power,
        mining_fatigue: (f.fatigue > 0).then(|| i32::from(f.fatigue) - 1),
        eye_in_water: f.in_water,
        on_ground: f.on_ground,
    };
    dig::destroy_progress_with(state, item, &c)
}

/// `Entity.getScoreboardName`: a player's profile name (from the tab list), else the UUID.
fn scoreboard_name<'a>(
    t: &'a super::entity::Tracker,
    e: &'a ghast_entity::Entity,
    buf: &'a mut [u8; 36],
) -> &'a str {
    match t.scoreboard_name(e) {
        Some(n) => n,
        None => e.uuid().hyphenated().encode_lower(buf),
    }
}

/// The resolved entity ids (the per-version table tests).
#[cfg(test)]
pub(super) fn entity_ids_for_test() -> ([i32; 7], [i32; 2], [i32; 2], i32) {
    EntityIds::get().tuple()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `spawn_entity` of type `ty` at `pos` (no rotation, no velocity).
    fn spawn_raw(eid: i32, uuid: u128, ty: &str, pos: [f64; 3]) -> RawPacket {
        use super::super::proto::play::clientbound as cb;
        use bytes::BufMut;
        use ghast_protocol::codec::McWrite;
        let ty = super::super::data::entity_by_name(ty).unwrap().id;
        let mut b = bytes::BytesMut::new();
        b.put_varint(eid);
        b.put_u128(uuid);
        b.put_varint(i32::from(ty));
        for v in pos {
            b.put_f64(v);
        }
        b.put_u8(0);
        b.put_i8(0);
        b.put_i8(0);
        b.put_i8(0);
        b.put_varint(0);
        RawPacket::new(cb::id::SPAWN_ENTITY, b.freeze())
    }

    /// `isAlive` decides whether a shulker collides: a health that is not above 0 (NaN
    /// included) makes it dead.
    #[test]
    fn dead_shulkers_do_not_collide() {
        use super::super::proto::play::clientbound as cb;
        use bytes::BufMut;
        use ghast_protocol::codec::McWrite;
        for (health, collides) in [
            (None, true),
            (Some(10.0f32), true),
            (Some(0.0), false),
            (Some(f32::NAN), false),
        ] {
            let mut s = ModernSim::test_overworld();
            s.set_entities(Some(ghast_entity::Config::default()));
            s.world_packet(&spawn_raw(7, 0x77, "shulker", [1.5, 0.0, 0.5]))
                .unwrap();
            if let Some(h) = health {
                // entity_metadata: LivingEntity health (index 9, float serializer 3).
                let mut b = bytes::BytesMut::new();
                b.put_varint(7);
                b.put_u8(super::super::entity::meta::HEALTH);
                b.put_varint(3);
                b.put_f32(h);
                b.put_u8(0xFF);
                s.world_packet(&RawPacket::new(cb::id::ENTITY_METADATA, b.freeze()))
                    .unwrap();
            }
            let (mut boxes, mut boat) = (Vec::new(), Vec::new());
            let player = modern::PlayerState::new([0.5, 0.0, 0.5], 0.0, 0.0);
            collect_colliders(
                s.entities.as_ref(),
                None,
                &player,
                None,
                &mut boxes,
                &mut boat,
                &s.own.mounts,
            );
            assert_eq!(boxes.len(), usize::from(collides), "health {health:?}");
        }
    }

    /// `Entity.push`: a spectator player (noPhysics) pushes nothing, a survival one does, and a
    /// dying mob still does (its aiStep runs until it is removed).
    #[test]
    fn spectators_do_not_push_dying_mobs_do() {
        use super::super::proto::play::clientbound as cb;
        use bytes::BufMut;
        use ghast_protocol::codec::McWrite;
        let pushed = |ty: &str, game_mode: Option<i32>, health: Option<f32>| {
            let mut s = ModernSim::test_overworld();
            s.set_entities(crate::client::entity_config(
                crate::Interests::ENTITIES,
                super::super::GAME.caps(),
            ));
            let uuid = 0x55u128;
            if let Some(gm) = game_mode {
                // player_info: add_player + update_game_mode.
                let mut b = bytes::BytesMut::new();
                b.put_u8(0b101);
                b.put_varint(1);
                b.put_u128(uuid);
                b.put_string("Alex").unwrap();
                b.put_varint(0);
                b.put_varint(gm);
                s.world_packet(&RawPacket::new(cb::id::PLAYER_INFO, b.freeze()))
                    .unwrap();
            }
            s.world_packet(&spawn_raw(9, uuid, ty, [0.8, 64.0, 0.5]))
                .unwrap();
            if let Some(h) = health {
                let mut b = bytes::BytesMut::new();
                b.put_varint(9);
                b.put_u8(super::super::entity::meta::HEALTH);
                b.put_varint(3);
                b.put_f32(h);
                b.put_u8(0xFF);
                s.world_packet(&RawPacket::new(cb::id::ENTITY_METADATA, b.freeze()))
                    .unwrap();
            }
            let t = s.entities.as_mut().unwrap();
            assert!(t.get(9).is_some(), "{ty} spawned");
            t.mark_column_loaded(0, 0);
            s.player = modern::PlayerState::new([0.5, 64.0, 0.5], 0.0, 0.0);
            let mut pose = Pose::default();
            s.push_player(&mut pose, false);
            s.player.vel[0] != 0.0
        };
        assert!(pushed("player", Some(0), None));
        assert!(!pushed("player", Some(3), None));
        assert!(pushed("zombie", None, None));
        assert!(pushed("zombie", None, Some(0.0)));
    }

    /// A player that pushes the local player is judged by its team under its profile name,
    /// which comes from the tab list: with entity tracking as the client sets it up for
    /// `Interests::ENTITIES` alone the name must still be known.
    #[test]
    fn pushing_players_are_judged_by_their_profile_name() {
        use super::super::proto::play::clientbound as cb;
        use bytes::BufMut;
        use ghast_protocol::codec::McWrite;
        let mut s = ModernSim::test_overworld();
        s.set_entities(crate::client::entity_config(
            crate::Interests::ENTITIES,
            super::super::GAME.caps(),
        ));
        let uuid = 0x1234_5678_9abc_def0_1122_3344_5566_7788u128;
        // player_info: add_player (action bit 0) for one profile, no properties.
        let mut b = bytes::BytesMut::new();
        b.put_u8(1);
        b.put_varint(1);
        b.put_u128(uuid);
        b.put_string("Steve").unwrap();
        b.put_varint(0);
        let info = RawPacket::new(cb::id::PLAYER_INFO, b.freeze());
        // spawn_entity: a player next to the local one.
        let player = super::super::data::entity_by_name("player").unwrap().id;
        let mut b = bytes::BytesMut::new();
        b.put_varint(42);
        b.put_u128(uuid);
        b.put_varint(i32::from(player));
        b.put_f64(0.5);
        b.put_f64(64.0);
        b.put_f64(0.5);
        b.put_u8(0);
        b.put_i8(0);
        b.put_i8(0);
        b.put_i8(0);
        b.put_varint(0);
        let spawn = RawPacket::new(cb::id::SPAWN_ENTITY, b.freeze());
        // What the client lets through to the sim.
        let wanted = s.entity_packet_ids();
        for raw in [&info, &spawn] {
            if wanted.contains(&raw.id) {
                s.world_packet(raw).unwrap();
            }
        }
        let t = s.entities.as_ref().unwrap();
        let e = t.get(42).expect("the player spawned");
        let mut buf = [0u8; 36];
        assert_eq!(scoreboard_name(t, e, &mut buf), "Steve");
        // The names-only list is not the tab list the behaviour sees (it did not ask for it).
        assert_eq!(t.players().count(), 0);
        // Vanilla skips a player spawn whose profile is not in the tab list.
        s.world_packet(&spawn_raw(43, 0x99, "player", [0.5, 64.0, 0.5]))
            .unwrap();
        assert!(s.entities.as_ref().unwrap().get(43).is_none());
    }

    /// Grim compatibility: a status-only move whose feet height differs from the sent one gets
    /// the position (and the sent bookkeeping follows); off, or with the same height, nothing
    /// changes.
    #[test]
    fn forced_step_position() {
        use ghast_physics::Packet as P;
        let status = P::Move {
            pos: None,
            look: None,
            on_ground: true,
            horizontal_collision: false,
        };
        let mut p = modern::PlayerState::new([0.5, 4.0, 0.5], 0.0, 0.0);
        p.sent.pos = [0.5, 4.000_061_962_301_82, 0.5];
        let mut packets = ghast_physics::Packets::new();
        packets.push(status);
        force_modern_position(&mut packets, &mut p, ForceStepPosition::Always);
        assert_eq!(
            packets.as_slice(),
            [P::Move {
                pos: Some([0.5, 4.0, 0.5]),
                look: None,
                on_ground: true,
                horizontal_collision: false,
            }]
        );
        assert_eq!(p.sent.pos, [0.5, 4.0, 0.5]);
        let mut packets = ghast_physics::Packets::new();
        packets.push(status);
        force_modern_position(&mut packets, &mut p, ForceStepPosition::Always);
        assert_eq!(packets.as_slice(), [status]);
    }

    /// The engine's teleport path (`ModernSim::teleport`, fed from the decoded `Teleport`) lands
    /// exactly where `modern::PlayerState::apply_teleport` does — the function the oracle's
    /// teleport goldens (`tests/golden/26.1/teleports.jsonl.gz`) prove — for random
    /// relative bits, deltas, rotations and prior motion.
    #[test]
    fn teleport_matches_the_proven_physics_call() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..2000 {
            let mut sim = ModernSim::new();
            let start = [rnd() * 64.0 - 32.0, rnd() * 100.0, rnd() * 64.0 - 32.0];
            sim.player.set_pos(start[0], start[1], start[2]);
            sim.player.vel = [rnd() - 0.5, rnd() - 0.5, rnd() - 0.5];
            sim.player.yaw = (rnd() * 720.0 - 360.0) as f32;
            sim.player.pitch = (rnd() * 180.0 - 90.0) as f32;
            let mut pose = Pose::default();
            sync_pose_26(&mut pose, &sim.player);
            let mut direct = sim.player;
            let relative = (rnd() * 512.0) as u32 & 0x1ff;
            let t = Teleport {
                x: rnd() * 40.0 - 20.0,
                y: rnd() * 40.0 - 20.0,
                z: rnd() * 40.0 - 20.0,
                yaw: (rnd() * 720.0 - 360.0) as f32,
                pitch: (rnd() * 200.0 - 100.0) as f32,
                flags: (relative & 0x1f) as i8,
                teleport_id: Some(1),
                relative,
                delta: Vec3::new(
                    rnd() * 40.0 - 20.0,
                    rnd() * 40.0 - 20.0,
                    rnd() * 40.0 - 20.0,
                ),
            };
            sim.teleport(&mut pose, &t);
            let _ = direct.apply_teleport(
                [t.x, t.y, t.z],
                [t.delta.x, t.delta.y, t.delta.z],
                t.yaw,
                t.pitch,
                relative,
            );
            assert_eq!(sim.player, direct, "{t:?}");
            assert_eq!(
                pose.pos,
                Vec3::new(direct.pos[0], direct.pos[1], direct.pos[2])
            );
            assert_eq!((pose.yaw, pose.pitch), (direct.yaw, direct.pitch));
        }
    }
}
