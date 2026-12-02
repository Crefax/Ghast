//! 1.16.5: the chunk store and the vanilla-exact physics.

use ghast_protocol::{BlockPos, RawPacket};

use super::*;
use crate::common::{Abilities, Controls, Outbound, Pose, Teleport, Vec3};
use crate::hands::{BlockQuery, HeldItem};

// ---- 1.16.5: world + stand-still mover --------------------------------------------------

/// 1.16.5: the chunk store and the stand-still mover (no 1.16 physics yet).
pub(crate) struct Sim16 {
    world: ghast_world::v1_16_5::World,
    player: ghast_physics::v1_16_5::PlayerState,
    packets: ghast_physics::Packets,
    rec: Option<crate::record::Recorder>,
    force_step_position: ForceStepPosition,
    entities: Option<ghast_entity::v1_16_5::Tracker>,
    /// Block changes since the last drain (position, version raw state), when collected.
    updates: BlockUpdates,
    /// The session's last join and respawn packets: a tracker started mid-session replays
    /// them to learn our entity id and dimension.
    session: SessionPackets,
    /// The world keeps block entities (signs, tile entity NBT).
    block_entities: bool,
    /// Other entities push the player ([`Sim::set_entity_push`]).
    entity_push: bool,
    /// With entity tracking: the teams' collision rules (`teams` packets).
    teams: Option<Box<super::teams::Teams>>,
    /// The player's scoreboard name (team rules).
    profile_name: Box<str>,
    /// This tick's entity scratch (see [`Sim16::entities_around`]).
    around: Around16,
    /// Where the client world files the player: its position after its last tick.
    filed_pos: [f64; 3],
    /// Movement state beyond the player (the dimension type, riptide).
    ext: ghast_physics::v1_16_5::PlayerExt,
    /// The tick takes the slow path: entity tracking, an extension state that changes the
    /// movement or a use the riptide follows ([`Sim16::update_slow`]); a use that starts takes
    /// it too.
    slow: bool,
    /// Riptide: the tridents in the hands, the rain, the use (see [`Riptide16`]).
    rt: Riptide16,
    /// `ClientPlayerInteractionManager.unacknowledgedPlayerActions`: the dig actions the
    /// server has not answered yet.
    unacked: crate::sim::predict::Unacked,
    /// An answer moved the player back ([`Sim::take_snap`]).
    snapped: bool,
    /// Gliding: the server's flag 7 and the firework rockets attached to us (see [`Glide16`]).
    glide: Box<Glide16>,
    /// The boat we ride and control (`set_passengers` naming us, with entity tracking).
    ride: Option<Box<Ride16>>,
    /// The answer to a server packet that goes out at once (`vehicle_move`).
    reply: Option<Outbound>,
    /// The boat the player left (see [`Parked16`]).
    parked: Option<Parked16>,
    /// The boat the player left last (see [`LeftBoat16`]).
    left_boat: Option<Box<LeftBoat16>>,
    /// Living mounts: the item ids in our hands and the attributes the server sent for the
    /// mount types around (see [`Mounts16`]).
    mounts: Box<Mounts16>,
    /// The flags byte (entity data index 0) the server last sent for our entity.
    server_flags: Option<u8>,
    /// The absorption the server last sent for our entity (player entity data; 0 before any).
    absorption: f32,
    /// `absorption` changed since the engine last took it.
    /// Our living flags (entity data index 7) when a packet set them (taken per tick).
    living_flags: Option<u8>,
    absorption_dirty: bool,
    /// Blocks pistons move (the client runs the piston itself on a block-event packet).
    pistons: ghast_physics::v1_16_5::Pistons,
    /// World changes of the pistons, applied right away (kept to reuse the allocation).
    piston_edits: ghast_physics::v1_16_5::Edits,
    /// An unmodelled piston condition in the last movement step or the packets since
    /// ([`super::WorldView::piston_uncertain`]): the player's `age` when it was raised (it
    /// holds while that counter has not moved on, so the plain tick never touches it).
    piston_uncertain_at: Option<i32>,
    /// Client ticks so far: the world time pistons compare (it advances by one per tick).
    piston_time: i64,
    /// What the pistons' pushes of other entities carry between ticks, by entity id.
    piston_carry: Vec<(i32, ghast_physics::v1_16_5::PistonCarry)>,
    /// A piston moved a shulker off its block in the last tick (it pushes from there at its
    /// next tick before it sits back).
    piston_moved_shulker: bool,
}

/// A boat the player drove and left: the client moved it, the server sends no move for it, so
/// it stays where the player left it until the server moves it.
#[derive(Debug, Clone, Copy)]
struct Parked16 {
    id: i32,
    pos: [f64; 3],
    bb: [f64; 6],
    /// The tracker's position of it when the player left (a different one: the server moved it).
    tracked: Option<[f64; 3]>,
}

/// `park` from inside a tick (the tick count advances at its end) or between ticks.
const PARK_IN_TICK: i64 = 1;
const PARK_BETWEEN_TICKS: i64 = 0;

/// The boat the player last left, as it was then: a boat the client does not move keeps its
/// turn (`yawVelocity`, never decayed) and paddle flags; boarded again before it ticked, it is
/// exactly this.
#[derive(Debug)]
struct LeftBoat16 {
    id: i32,
    /// The client tick count (the sim's `piston_time`) of the next tick after it left.
    tick: i64,
    boat: ghast_physics::v1_16_5::Boat,
}

/// The client position and box of entity `id`: the tracker's, or where a parked boat is.
fn view(
    t: &ghast_entity::v1_16_5::Tracker,
    parked: Option<Parked16>,
    id: i32,
) -> (Option<[f64; 3]>, Option<[f64; 6]>) {
    // The client view holds where we left it (see `Tracker::client_vehicle_moved`) until an
    // interpolation step re-centres its box.
    if let Some(k) = parked
        && k.id == id
        && t.client_position(id) == k.tracked
        && (k.tracked.is_none() || t.client_box(id) == Some(k.bb))
    {
        return (Some(k.pos), Some(k.bb));
    }
    (t.client_position(id), t.client_box(id))
}

/// The minecart the player sits in: its entity id and its client-side interpolation.
#[derive(Debug)]
struct Cart16 {
    id: i32,
    cart: ghast_physics::v1_16_5::Minecart,
}

/// What riding a living mount reads beyond the tracker: the item ids in our hands (a pig or
/// strider follows a rider holding its stick) and, per entity of a mount type, the movement
/// speed and horse jump strength attributes of its last attributes packet.
#[derive(Debug, Default)]
struct Mounts16 {
    hands: [Option<i32>; 2],
    seen: Vec<MountSeen16>,
    /// The mount we got off by sneaking (it still lists us until the server says otherwise).
    left: Option<i32>,
}

/// What the server sent for an entity of a mount type: its movement speed and horse jump
/// strength attributes, its saddle and its boost time (entity data); and, from its spawn packet
/// on, the mob as the client watches it (`shadow`, see [`ghast_physics::v1_16_5::Mount::watched`]):
/// what the player boards.
#[derive(Debug, Clone, Copy)]
struct MountSeen16 {
    id: i32,
    speed: f64,
    jump: f64,
    saddled: bool,
    boost: Option<i32>,
    /// `None`: its spawn was not seen, or another entity rides it (not modelled).
    shadow: Option<ghast_physics::v1_16_5::Mount>,
}

impl Mounts16 {
    /// A hand holds the stick that steers `kind`.
    fn holds_stick(&self, kind: ghast_physics::v1_16_5::MountKind) -> bool {
        use ghast_physics::v1_16_5::MountKind;
        let stick = match kind {
            MountKind::Pig => "carrot_on_a_stick",
            MountKind::Strider => "warped_fungus_on_a_stick",
            _ => return false,
        };
        self.hands.iter().flatten().any(|&id| {
            u16::try_from(id)
                .ok()
                .and_then(ghast_data::v1_16_5::Item::from_id)
                .is_some_and(|i| i.info().name == stick)
        })
    }
}

/// One client tick of every mount the client watches (`tick_watched`), where the client world
/// ticks it (a loaded column); one another entity rides is no longer modelled.
#[cold]
#[inline(never)]
fn tick_watched_mounts(
    mounts: &mut Mounts16,
    t: &ghast_entity::v1_16_5::Tracker,
    w: &ghast_world::v1_16_5::World,
    ultrawarm: bool,
    vehicle: Option<i32>,
) {
    let me = t.self_id();
    for s in &mut mounts.seen {
        if s.shadow.is_none() || vehicle == Some(s.id) {
            continue;
        }
        let Some(e) = t.get(s.id) else {
            continue;
        };
        if e.vehicle().is_some() || e.passengers().iter().any(|&p| Some(p) != me) {
            s.shadow = None;
            continue;
        }
        if !t.client_ticks(e, |x, z| w.is_column_loaded(x, z)) {
            continue;
        }
        if let Some(m) = s.shadow.as_mut() {
            ghast_physics::v1_16_5::tick_watched(m, w, ultrawarm);
        }
    }
}

/// A watched mount that pushed the player (`rank`: its tick-order key in the push lists) takes
/// the opposite push itself.
#[cold]
#[inline(never)]
fn watched_mount_pushed(
    mounts: &mut Mounts16,
    t: &ghast_entity::v1_16_5::Tracker,
    rank: u32,
    player: [f64; 2],
) {
    for s in &mut mounts.seen {
        if t.client_tick_rank(s.id).map(|r| r.saturating_mul(4)) == Some(rank)
            && let Some(m) = s.shadow.as_mut()
        {
            m.pushed_player(player);
            return;
        }
    }
}

/// The tracker's client view of the mount we ride is ours: its position, box and ground flag; a
/// mount the client moves also drops its interpolation and is its own tracked position every
/// tick (`LivingEntity.tickMovement`), what the server's moves start from once it no longer is.
#[cold]
#[inline(never)]
fn mount_view(t: &mut ghast_entity::v1_16_5::Tracker, id: i32, m: &ghast_physics::v1_16_5::Mount) {
    let b = m.bb;
    let bb = [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z];
    if m.controlled() {
        t.client_vehicle_moved(id, m.pos, bb, m.yaw, m.tracked);
    }
    t.client_pushed(id, m.pos, bb, m.on_ground);
}

/// We left the living mount we rode (`ride` is then empty): the client watches it again from
/// where it is.
fn unmount(ride: &mut Option<Box<Ride16>>, mounts: &mut Mounts16) {
    if let Some(r) = ride.take() {
        match *r {
            Ride16::Mount(Mount16 { id, mut mount }) => {
                mount.leave();
                if let Some(s) = mounts.seen.iter_mut().find(|a| a.id == id) {
                    s.shadow = Some(mount);
                }
            }
            other => *ride = Some(Box::new(other)),
        }
    }
}

/// The living mount the player rides: its entity id and its client-side state.
#[derive(Debug)]
struct Mount16 {
    id: i32,
    mount: ghast_physics::v1_16_5::Mount,
}

/// The mount type of a tracked entity.
fn mount_kind(e: &ghast_entity::Entity) -> Option<ghast_physics::v1_16_5::MountKind> {
    ghast_physics::v1_16_5::MountKind::from_name(ghast_entity::v1_16_5::info(e.entity_type())?.name)
}

/// The boat the player rides: its entity id and its client-side state.
#[derive(Debug)]
struct BoatRide16 {
    id: i32,
    boat: ghast_physics::v1_16_5::Boat,
}

/// The vehicle the player rides (one box, so the sim's layout does not change with it): the boat
/// it controls or the minecart the server moves.
#[derive(Debug)]
enum Ride16 {
    Boat(BoatRide16),
    Cart(Cart16),
    Mount(Mount16),
}

impl Ride16 {
    fn id(&self) -> i32 {
        match self {
            Ride16::Boat(r) => r.id,
            Ride16::Cart(c) => c.id,
            Ride16::Mount(m) => m.id,
        }
    }
}

fn boat_mut(r: &mut Option<Box<Ride16>>) -> Option<&mut BoatRide16> {
    match r.as_deref_mut() {
        Some(Ride16::Boat(b)) => Some(b),
        _ => None,
    }
}

fn mount_mut(r: &mut Option<Box<Ride16>>) -> Option<&mut Mount16> {
    match r.as_deref_mut() {
        Some(Ride16::Mount(m)) => Some(m),
        _ => None,
    }
}

fn cart_mut(r: &mut Option<Box<Ride16>>) -> Option<&mut Cart16> {
    match r.as_deref_mut() {
        Some(Ride16::Cart(c)) => Some(c),
        _ => None,
    }
}

/// What the 1.16.5 glide reads beyond the physics state: our shared flags and the firework
/// rockets attached to us, decoded once an elytra was seen in the chest slot.
#[derive(Debug, Default)]
struct Glide16 {
    /// Our entity data, rocket spawns and entity removals are read (an elytra was equipped on a
    /// jump press in the air).
    watch: bool,
    /// Firework rockets spawned but not (yet) known as attached to us: id, spawn position.
    pending: Vec<(i32, [f64; 3])>,
    /// The rockets attached to us (`FireworkRocketEntity` with us as its shooter).
    rockets: Vec<Rocket16>,
}

/// A firework rocket attached to us, as the client world has it.
#[derive(Clone, Copy, Debug)]
struct Rocket16 {
    id: i32,
    /// Its position: the spawn position, then ours after each of its ticks.
    pos: [f64; 3],
    /// In its chunk's entity section (`updateNeeded`): it ticks while that chunk is loaded.
    filed: bool,
    /// It ticks before us in the client world's entity map (with entity tracking; else after).
    before: bool,
}

/// Rockets spawned near us that may still get attached (a bound against a flood of rockets).
const MAX_PENDING_ROCKETS_16: usize = 32;
/// The 1.16.5 entity type id of `firework_rocket`.
const FIREWORK_ROCKET_16: i32 = 27;

/// What the engine's look at the held items ([`Sim::item_use_facts`], through `&self`) leaves
/// for the tick. Boxed: interior mutability inline in [`Sim16`] would cost every `&Sim16`
/// borrow of the engine its no-alias guarantees.
#[derive(Debug, Default)]
struct HeldCells {
    /// Per hand (main, off): the riptide level of the trident there (0: none), whether that
    /// hand's use would start (`HeldItem::usable` and the food rule, as the hands decide), and
    /// the player's age when the engine looked (an empty hand is not looked at: an older entry
    /// is stale).
    hands: std::cell::Cell<[(u8, bool, i32); 2]>,
    /// A riptide trident was held: our entity data is read from now on (the spin flag).
    watch: std::cell::Cell<bool>,
    /// The packet filter must change ([`Sim::take_filter_dirty`]).
    filter_dirty: std::cell::Cell<bool>,
}

/// What the 1.16.5 riptide reads beyond the physics state.
#[derive(Debug)]
struct Riptide16 {
    /// See [`HeldCells`].
    held: Box<HeldCells>,
    /// The use in progress (riptide level of its hand), and the player ticks it lasted.
    using: Option<u8>,
    use_ticks: u32,
    /// `World.rainGradient` (game state packets).
    rain_level: f32,
    /// The dimension type has sky light (no rain without it).
    sky: bool,
    /// The world's hashed seed (biome zoom, `BiomeAccess`).
    seed: i64,
    /// Our entity id (the join packet).
    own_id: i32,
}

impl Default for Riptide16 {
    fn default() -> Self {
        Riptide16 {
            held: Box::default(),
            using: None,
            use_ticks: 0,
            rain_level: 0.0,
            sky: true,
            seed: 0,
            own_id: i32::MIN,
        }
    }
}

/// `VoronoiBiomeAccessType.getBiome`: the biome cell (quart position) whose biome the block at
/// `x`, `y`, `z` has, for the world's hashed seed. The client decodes the dimension type from
/// the join packet with `DimensionType.CODEC`, which always builds the 3D access type.
fn voronoi_cell(seed: i64, x: i32, y: i32, z: i32) -> [i32; 3] {
    // SeedMixer.mixSeed.
    let mix = |s: i64, salt: i64| {
        s.wrapping_mul(
            s.wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407),
        )
        .wrapping_add(salt)
    };
    let distribute = |s: i64| (f64::from((s >> 24).rem_euclid(1024) as i32) / 1024.0 - 0.5) * 0.9;
    let (x, y, z) = (x - 2, y - 2, z - 2);
    let base = [x >> 2, y >> 2, z >> 2];
    let frac = [
        f64::from(x & 3) / 4.0,
        f64::from(y & 3) / 4.0,
        f64::from(z & 3) / 4.0,
    ];
    let mut best = 0;
    let mut dist = 0.0;
    for o in 0..8 {
        let hi = [o & 4 != 0, o & 2 != 0, o & 1 != 0];
        let c: [i64; 3] = std::array::from_fn(|i| i64::from(base[i] + i32::from(hi[i])));
        let f: [f64; 3] = std::array::from_fn(|i| if hi[i] { frac[i] - 1.0 } else { frac[i] });
        let mut l = mix(seed, c[0]);
        l = mix(l, c[1]);
        l = mix(l, c[2]);
        l = mix(l, c[0]);
        l = mix(l, c[1]);
        l = mix(l, c[2]);
        let d = distribute(l);
        l = mix(l, seed);
        let e = distribute(l);
        l = mix(l, seed);
        let g = distribute(l);
        let sq = |v: f64| v * v;
        let v = sq(f[2] + g) + sq(f[1] + e) + sq(f[0] + d);
        if o == 0 || dist > v {
            best = o;
            dist = v;
        }
    }
    [
        base[0] + i32::from(best & 4 != 0),
        base[1] + i32::from(best & 2 != 0),
        base[2] + i32::from(best & 1 != 0),
    ]
}

/// A byte field of a 1.16.5 dimension type compound (`ultrawarm`, `has_skylight`).
fn dimension_flag(dimension: &ghast_protocol::nbt::RawNbt, name: &str) -> Option<bool> {
    use ghast_protocol::nbt::Tag;
    let Ok(Some(t)) = dimension.parse() else {
        return None;
    };
    match t.tag.as_compound().and_then(|c| c.get(name)) {
        Some(Tag::Byte(b)) => Some(*b != 0),
        _ => None,
    }
}

/// The riptide level (`Enchantments` list, `minecraft:riptide`) and the `Damage` of a 1.16.5
/// stack's NBT.
fn trident_nbt(s: &ghast_inventory::Stack) -> (u8, i32) {
    use ghast_protocol::nbt::Tag;
    let Some(root) = s.nbt().and_then(|n| n.parse().ok().flatten()) else {
        return (0, 0);
    };
    let Some(c) = root.tag.as_compound() else {
        return (0, 0);
    };
    let num = |t: Option<&Tag>| match t {
        Some(Tag::Short(v)) => i32::from(*v),
        Some(Tag::Int(v)) => *v,
        Some(Tag::Byte(v)) => i32::from(*v),
        _ => 0,
    };
    let mut level = 0;
    if let Some(Tag::List(l)) = c.get("Enchantments") {
        for e in l.items.iter().filter_map(Tag::as_compound) {
            if matches!(e.get("id"), Some(Tag::String(n)) if n == "minecraft:riptide") {
                level = u8::try_from(num(e.get("lvl")).clamp(0, 255)).unwrap_or(0);
                break;
            }
        }
    }
    (level, num(c.get("Damage")))
}

/// The entities around the player this tick.
#[derive(Debug, Default)]
struct Around16 {
    /// The boxes the player collides with.
    boxes: Vec<ghast_physics::math::Aabb>,
    /// The pushes of the entities that tick after the player, in tick order.
    after: Vec<(u32, ghast_physics::v1_16_5::Pusher)>,
    /// The pushes of the entities that tick before it.
    before: Vec<(u32, ghast_physics::v1_16_5::Pusher)>,
    /// The tracker's client view ticked this tick (in [`Sim::step`]).
    ticked: bool,
    /// What the riptide spin can touch this tick.
    others: Vec<ghast_physics::v1_16_5::OtherEntity>,
    /// Pushing entities that ride a vehicle, as the client view held them before this tick
    /// (id, vehicle, position, box): they push from there when their vehicle ticks.
    riders: Vec<(i32, i32, [f64; 3], [f64; 6])>,
    /// Empty boats that tick after the player and may push it: they take the opposite push.
    empty_boats_after: Vec<ghast_physics::v1_16_5::Pusher>,
    /// The empty boats whose last tick pushed the player: their position and the velocity
    /// they took (read when the player boards one before its next tick).
    boat_pushes: Vec<([f64; 3], [f64; 2])>,
}

/// Per entity type: the player collides with it.
const COLLIDES: u8 = 1;
/// Per entity type: a living entity of this type pushes the player.
const PUSH_LIVING: u8 = 2;
/// Per entity type: its tick pushes the player like a boat.
const PUSH_BOAT: u8 = 4;

/// An empty boat near the player: when its tick pushes the player it takes the opposite push
/// (kept in [`Around16::boat_pushes`]). `now`: it ticks before the player, or the player has
/// ticked already; else it is kept for after the player's tick.
#[cold]
#[inline(never)]
fn empty_boat(
    a: &mut Around16,
    pusher: &ghast_physics::v1_16_5::Pusher,
    now: bool,
    p: &ghast_physics::v1_16_5::PlayerState,
    filed: [f64; 3],
    world: &ghast_world::v1_16_5::World,
) {
    if !now {
        a.empty_boats_after.push(*pusher);
        return;
    }
    if let Some(dv) =
        ghast_physics::v1_16_5::boat_push_from_player(pusher.pos, &pusher.bb, p, filed, world)
    {
        a.boat_pushes.push((pusher.pos, dv));
    }
}

/// The pushes of entities that ride a vehicle the bot is not in (`tickPassenger`: right after
/// their vehicle's tick, in seat order, from where they sat before their tick). `p_bb` / `at` /
/// `m` as for the other pushers.
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn rider_pushes(
    t: &ghast_entity::v1_16_5::Tracker,
    a: &mut Around16,
    p_bb: &ghast_physics::math::Aabb,
    at: &ghast_physics::math::Aabb,
    m: [f64; 3],
    entity_push: bool,
    teams: Option<&crate::sim::teams::Teams>,
    own: &str,
    loaded: &impl Fn(i32, i32) -> bool,
) {
    if !entity_push {
        return;
    }
    let me = t.self_id();
    for &(id, v, pos, b) in &a.riders {
        let Some(ve) = t.get(v) else { continue };
        // Not in the same vehicle (isConnectedThroughVehicle), and the vehicle ticks.
        if me.is_some_and(|me| ve.passengers().contains(&me)) || !t.client_ticks(ve, loaded) {
            continue;
        }
        let Some(e) = t.get(id) else { continue };
        if t.is_spectator(e) || !t.client_alive(id) {
            continue;
        }
        let before = t.ticks_before_self(v);
        let (margin, from) = if before { ([0.25; 3], p_bb) } else { (m, at) };
        if !near(&b, from, margin) {
            continue;
        }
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
        let kind = if entity_bits(e) & PUSH_BOAT != 0 {
            ghast_physics::v1_16_5::PushKind::Boat
        } else {
            ghast_physics::v1_16_5::PushKind::Living
        };
        let seat = ve.passengers().iter().position(|&x| x == id).unwrap_or(0);
        let rank = t
            .client_tick_rank(v)
            .unwrap_or(u32::MAX)
            .saturating_mul(4)
            .saturating_add(1 + seat.min(2) as u32);
        let pusher = ghast_physics::v1_16_5::Pusher::new(pos, aabb(b), kind);
        if before {
            a.before.push((rank, pusher));
        } else {
            a.after.push((rank, pusher));
        }
    }
}

/// [`COLLIDES`] / [`PUSH_LIVING`] / [`PUSH_BOAT`] of a 1.16.5 entity (players push).
/// The 1.16.5 registry name of an entity's type (players: `"player"`).
fn type_name(e: &ghast_entity::Entity) -> Option<&'static str> {
    static NAMES: std::sync::OnceLock<Box<[Option<&'static str>]>> = std::sync::OnceLock::new();
    let names = NAMES.get_or_init(|| {
        let types = ghast_data::v1_16_5::entities();
        let n = types
            .iter()
            .map(|t| usize::from(t.id) + 1)
            .max()
            .unwrap_or(0);
        let mut v = vec![None; n];
        for t in types {
            v[usize::from(t.id)] = Some(t.name);
        }
        v.into_boxed_slice()
    });
    match e.entity_type() {
        ghast_entity::EntityType::Player => Some("player"),
        ghast_entity::EntityType::Registry(id) => names.get(usize::from(id)).copied().flatten(),
        _ => None,
    }
}

fn entity_bits(e: &ghast_entity::Entity) -> u8 {
    use ghast_physics::v1_16_5 as phys;
    static BITS: std::sync::OnceLock<Box<[u8]>> = std::sync::OnceLock::new();
    let bits = BITS.get_or_init(|| {
        let types = ghast_data::v1_16_5::entities();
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
            if phys::collides(t.name) {
                b |= COLLIDES;
            }
            match phys::push_kind(t.name, true) {
                Some(phys::PushKind::Boat) => b |= PUSH_BOAT,
                Some(phys::PushKind::Living) => b |= PUSH_LIVING,
                _ => {}
            }
            v[usize::from(t.id)] = b;
        }
        v.into_boxed_slice()
    });
    match e.entity_type() {
        ghast_entity::EntityType::Player => PUSH_LIVING,
        ghast_entity::EntityType::Registry(id) => {
            let b = bits.get(usize::from(id)).copied().unwrap_or(0);
            // Living pushes only for living entities (the living-entity spawn packet).
            if e.class() == ghast_entity::EntityClass::Mob {
                b
            } else {
                b & !PUSH_LIVING
            }
        }
        _ => 0,
    }
}

fn aabb(b: [f64; 6]) -> ghast_physics::math::Aabb {
    ghast_physics::math::Aabb::new(b[0], b[1], b[2], b[3], b[4], b[5])
}

/// `true` when box `b` comes within `m` of the player's box on every axis.
fn near(b: &[f64; 6], p: &ghast_physics::math::Aabb, m: [f64; 3]) -> bool {
    !(b[3] < p.min_x - m[0]
        || b[0] > p.max_x + m[0]
        || b[4] < p.min_y - m[1]
        || b[1] > p.max_y + m[1]
        || b[5] < p.min_z - m[2]
        || b[2] > p.max_z + m[2])
}

impl std::fmt::Debug for Sim16 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sim16")
            .field("world", &self.world)
            .finish_non_exhaustive()
    }
}

impl Sim16 {
    /// Test hook: the chunk store.
    #[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    pub(crate) fn test_world(&self) -> &ghast_world::v1_16_5::World {
        &self.world
    }

    /// Test hook: sets one block.
    #[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
    pub(crate) fn test_set_block(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        st: ghast_data::v1_16_5::BlockState,
    ) {
        self.world.set_block_state(x, y, z, st);
    }

    pub(crate) fn new() -> Self {
        Sim16 {
            world: ghast_world::v1_16_5::World::new(config()),
            player: ghast_physics::v1_16_5::PlayerState::new([0.0; 3], 0.0, 0.0),
            packets: ghast_physics::Packets::new(),
            rec: None,
            force_step_position: ForceStepPosition::Off,
            entities: None,
            updates: BlockUpdates::default(),
            session: SessionPackets::default(),
            block_entities: false,
            entity_push: true,
            teams: None,
            profile_name: "".into(),
            around: Around16::default(),
            filed_pos: [0.0; 3],
            ext: ghast_physics::v1_16_5::PlayerExt::new(),
            slow: false,
            rt: Riptide16::default(),
            unacked: Default::default(),
            snapped: false,
            glide: Box::default(),
            ride: None,
            reply: None,
            parked: None,
            left_boat: None,
            mounts: Box::default(),
            server_flags: None,
            absorption: 0.0,
            living_flags: None,
            absorption_dirty: false,
            pistons: ghast_physics::v1_16_5::Pistons::new(),
            piston_edits: ghast_physics::v1_16_5::Edits::new(),
            piston_uncertain_at: None,
            piston_time: 0,
            piston_carry: Vec::new(),
            piston_moved_shulker: false,
        }
    }

    /// Whether the tick needs the slow path (entities, a non-default extension state, a use
    /// the riptide follows).
    fn update_slow(&mut self) {
        self.slow = self.entities.is_some()
            || self.ride.is_some()
            || !self.ext.is_inert()
            || self.rt.using.is_some()
            || !self.glide.rockets.is_empty();
    }

    /// The chest slot holds a usable elytra (`ElytraItem.isUsable`: damage below 431).
    fn elytra_equipped(inv: &ghast_inventory::Inventory) -> bool {
        inv.armor(1).is_some_and(|s| {
            u16::try_from(s.id())
                .ok()
                .and_then(ghast_data::v1_16_5::Item::from_id)
                .is_some_and(|i| i.info().name == "elytra")
                && s.damage_value(ghast_inventory::Version::V1_16_5) < 432 - 1
        })
    }

    /// The attached rockets that tick on this side of us in the client world's entity map
    /// (`FireworkRocketEntity.tick` with us as the shooter): a boost while we glide, then the
    /// rocket moves to our position. A rocket ticks only while the chunk at its position is
    /// loaded and it is filed in that chunk (`ClientWorld.tickEntity`, `checkEntityChunkPos`).
    #[cold]
    #[inline(never)]
    fn tick_rockets(&mut self, before: bool, yaw: f32, pitch: f32) {
        let w = &self.world;
        let loaded = |p: [f64; 3]| {
            w.is_column_loaded((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4)
        };
        let mut gone = false;
        for r in self.glide.rockets.iter_mut().filter(|r| r.before == before) {
            if !loaded(r.pos) {
                continue;
            }
            if r.filed {
                // Entity.baseTick: below y = -64 the rocket is removed, after this tick.
                if r.pos[1] < -64.0 {
                    r.id = i32::MIN;
                    gone = true;
                }
                ghast_physics::v1_16_5::rocket_boost(&mut self.player, &self.ext, yaw, pitch);
                r.pos = self.player.pos;
            }
            r.filed = loaded(r.pos);
        }
        if gone {
            self.glide.rockets.retain(|r| r.id != i32::MIN);
            self.update_slow();
        }
    }

    /// Which side of us each attached rocket ticks on this tick (the client world's entity map
    /// order, known with entity tracking; without it every rocket counts as after us).
    fn order_rockets(&mut self) {
        let t = self.entities.as_ref();
        for r in &mut self.glide.rockets {
            r.before = t.is_some_and(|t| t.ticks_before_self(r.id));
        }
    }

    /// A tick in the boat we control (`ghast_physics::v1_16_5::tick_boat`): the boat collides
    /// with the boxes the player collides with plus the living entities around (their boxes as
    /// the tracker holds them). On the client's own dismount (sneak) the player ticks in the
    /// same tick when it comes after the boat in the client world's order.
    #[cold]
    #[inline(never)]
    fn ride_tick(&mut self, input: &ghast_physics::TickInput) {
        let Some(r) = boat_mut(&mut self.ride) else {
            return;
        };
        let mut boat_boxes = self.around.boxes.clone();
        if let Some(t) = &self.entities {
            let me = t.self_id();
            for e in t.iter() {
                let living = matches!(e.entity_type(), ghast_entity::EntityType::Player)
                    || e.class() == ghast_entity::EntityClass::Mob;
                // Not its own passengers (isConnectedThroughVehicle).
                if !living
                    || Some(e.id()) == me
                    || e.vehicle() == Some(r.id)
                    || t.is_spectator(e)
                    || !t.client_alive(e.id())
                {
                    continue;
                }
                if let Some(b) = t.client_box(e.id()) {
                    boat_boxes.push(aabb(b));
                }
            }
        }
        let around = ghast_physics::v1_16_5::Surroundings::new()
            .with_entities(&self.around.boxes)
            .with_others(&self.around.others);
        let drove = r.boat.controlled();
        let still = ghast_physics::v1_16_5::tick_boat(
            &mut self.player,
            &mut self.ext,
            &mut r.boat,
            &around,
            &boat_boxes,
            input,
            &self.world,
            &mut self.packets,
        );
        if !still {
            // Our own dismount: the passengers behind us tick after it and push us; the
            // client's list of the boat loses us (their seats change at once).
            let id = r.id;
            if let Some(t) = self.entities.as_mut() {
                let behind: Vec<i32> = t.get(id).map_or(Vec::new(), |e| {
                    let l = e.passengers();
                    let me = t.self_id();
                    l.iter()
                        .position(|&x| Some(x) == me)
                        .map_or(Vec::new(), |i| l[i + 1..].to_vec())
                });
                for pid in behind {
                    let Some(&(_, _, pos, b)) = self.around.riders.iter().find(|x| x.0 == pid)
                    else {
                        continue;
                    };
                    let Some(e) = t.get(pid) else { continue };
                    if !self.entity_push || t.is_spectator(e) || entity_bits(e) & PUSH_LIVING == 0 {
                        continue;
                    }
                    let pusher = ghast_physics::v1_16_5::Pusher::new(
                        pos,
                        aabb(b),
                        ghast_physics::v1_16_5::PushKind::Living,
                    );
                    ghast_physics::v1_16_5::push_by(
                        &mut self.player,
                        self.filed_pos,
                        &self.world,
                        &pusher,
                    );
                }
                t.self_dismounted(id);
            }
        }
        if drove {
            // The other passengers sit where our move left the boat.
            let (id, b) = (r.id, r.boat.bb);
            if let Some(t) = self.entities.as_mut() {
                t.client_vehicle_moved(
                    id,
                    r.boat.pos,
                    [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
                    r.boat.yaw,
                    r.boat.tracked(),
                );
            }
        }
        if !still {
            let id = r.id;
            log::debug!("got off boat {id} (sneak)");
            let after = self
                .entities
                .as_ref()
                .is_some_and(|t| t.ticks_before_self(id));
            let bb = r.boat.bb;
            self.park(PARK_IN_TICK);
            if after {
                let mut boxes = self.around.boxes.clone();
                boxes.push(bb);
                let around = ghast_physics::v1_16_5::Surroundings::new()
                    .with_entities(&boxes)
                    .with_others(&self.around.others);
                let mut ti = *input;
                ti.yaw = self.player.yaw;
                ti.pitch = self.player.pitch;
                ghast_physics::v1_16_5::tick_ext(
                    &mut self.player,
                    &mut self.ext,
                    &around,
                    &ti,
                    &self.world,
                    &mut self.packets,
                );
            }
        }
    }

    /// The server's moves of the minecart we sit in (`onEntityPosition` / `onEntityUpdate`), and
    /// its removal (`ClientWorld.removeEntity` takes its passengers off).
    #[cold]
    #[inline(never)]
    fn cart_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let Some(c) = cart_mut(&mut self.ride) else {
            return Ok(());
        };
        let m = &mut c.cart;
        match raw.id {
            cb::id::ENTITY_TELEPORT => {
                let p: cb::EntityTeleport = raw.decode_as()?;
                if p.entity_id == c.id {
                    m.server_teleport([p.x, p.y, p.z], p.yaw, p.pitch);
                }
            }
            cb::id::REL_ENTITY_MOVE => {
                let p: cb::RelEntityMove = raw.decode_as()?;
                if p.entity_id == c.id {
                    m.server_update(Some([p.d_x, p.d_y, p.d_z]), None);
                }
            }
            cb::id::ENTITY_MOVE_LOOK => {
                let p: cb::EntityMoveLook = raw.decode_as()?;
                if p.entity_id == c.id {
                    m.server_update(Some([p.d_x, p.d_y, p.d_z]), Some((p.yaw, p.pitch)));
                }
            }
            cb::id::ENTITY_LOOK => {
                let p: cb::EntityLook = raw.decode_as()?;
                if p.entity_id == c.id {
                    m.server_update(None, Some((p.yaw, p.pitch)));
                }
            }
            cb::id::ENTITY_DESTROY => {
                let p: cb::EntityDestroy = raw.decode_as()?;
                if p.entity_ids.contains(&c.id) {
                    self.ride = None;
                    self.update_slow();
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A tick in the minecart we sit in (`ghast_physics::v1_16_5::tick_minecart`). On the
    /// client's own dismount (sneak) the player ticks in the same tick when it comes after the
    /// cart in the client world's order.
    #[cold]
    #[inline(never)]
    fn cart_tick(&mut self, input: &ghast_physics::TickInput) {
        let Some(c) = cart_mut(&mut self.ride) else {
            return;
        };
        let around = ghast_physics::v1_16_5::Surroundings::new()
            .with_entities(&self.around.boxes)
            .with_others(&self.around.others);
        let still = ghast_physics::v1_16_5::tick_minecart(
            &mut self.player,
            &mut self.ext,
            &mut c.cart,
            &around,
            input,
            &self.world,
            &mut self.packets,
        );
        if !still {
            let id = c.id;
            log::debug!("got off minecart {id} (sneak)");
            self.ride = None;
            let after = self
                .entities
                .as_ref()
                .is_some_and(|t| t.ticks_before_self(id));
            if after {
                ghast_physics::v1_16_5::tick_ext(
                    &mut self.player,
                    &mut self.ext,
                    &around,
                    input,
                    &self.world,
                    &mut self.packets,
                );
            }
        }
    }

    /// `set_passengers` naming us on a living mount the tracker knows: the mount from its client
    /// position, rotation, entity data and attributes. `false` for other entities.
    fn board_mount(&mut self, id: i32) -> bool {
        let Some(t) = self.entities.as_ref() else {
            return false;
        };
        let Some(e) = t.get(id) else {
            return false;
        };
        let Some(kind) = mount_kind(e) else {
            return false;
        };
        let shadow = self
            .mounts
            .seen
            .iter_mut()
            .find(|a| a.id == id)
            .and_then(|a| a.shadow.take())
            .filter(|m| m.kind == kind);
        let mut m = match shadow {
            // What the client held while it watched the mob: its interpolation, velocity, body,
            // walk animation, rearing.
            Some(mut m) => {
                m.board();
                m
            }
            None => {
                log::debug!("boarding {kind:?} {id} without its watched state (spawn not seen)");
                let pos = t.client_position(id).unwrap_or(e.position());
                let mut m =
                    ghast_physics::v1_16_5::Mount::new(kind, pos, e.yaw(), e.pitch(), e.head_yaw());
                m.tracked = e.position();
                if let Some(seen) = self.mounts.seen.iter().find(|a| a.id == id) {
                    m.speed_attribute = seen.speed;
                    m.jump_attribute = seen.jump;
                    m.saddled = seen.saddled;
                    if let Some(time) = seen.boost {
                        m.boost(time);
                    }
                }
                m
            }
        };
        m.rider_holds_stick = self.mounts.holds_stick(kind);
        // Entity.startRiding: the standing pose.
        let pl = &mut self.player;
        pl.pose = ghast_physics::v1_16_5::Pose::Standing;
        let [x, y, z] = pl.pos;
        pl.set_position(x, y, z);
        log::debug!(
            "riding {kind:?} {id} at {:?} (server {:?}, {} interpolation steps left), velocity {:?}, \
             on ground {}",
            m.pos,
            m.tracked,
            m.interpolation_steps(),
            m.vel,
            m.on_ground
        );
        self.parked = None;
        self.ride = Some(Box::new(Ride16::Mount(Mount16 { id, mount: m })));
        self.update_slow();
        true
    }

    /// Attributes, entity data and velocity packets of mount-type entities: what they say is kept
    /// for a later ride ([`MountSeen16`]); the mount we ride takes it at once.
    #[cold]
    #[inline(never)]
    fn mount_data_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_physics::v1_16_5::MountKind;
        use ghast_protocol::defs::p754::types::EntityMetadataValue as V;
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let id = ghast_protocol::Reader::new(&raw.body).read_varint()?;
        let Some(t) = self.entities.as_ref() else {
            return Ok(());
        };
        let Some(kind) = t.get(id).and_then(mount_kind) else {
            return Ok(());
        };
        let riding = matches!(self.ride.as_deref(), Some(Ride16::Mount(m)) if m.id == id);
        if raw.id == cb::id::ENTITY_VELOCITY {
            let p: cb::EntityVelocity = raw.decode_as()?;
            let (x, y, z) = (p.velocity.x, p.velocity.y, p.velocity.z);
            if riding {
                if let Some(m) = mount_mut(&mut self.ride) {
                    m.mount.server_velocity(x, y, z);
                }
            } else if let Some(m) = self
                .mounts
                .seen
                .iter_mut()
                .find(|a| a.id == id)
                .and_then(|a| a.shadow.as_mut())
            {
                m.server_velocity(x, y, z);
            }
            return Ok(());
        }
        let i = match self.mounts.seen.iter().position(|a| a.id == id) {
            Some(i) => i,
            None => {
                // Forget the entities the tracker no longer has.
                self.mounts.seen.retain(|a| t.get(a.id).is_some());
                self.mounts.seen.push(MountSeen16 {
                    id,
                    speed: kind.default_speed(),
                    jump: kind.default_jump(),
                    saddled: false,
                    boost: None,
                    shadow: None,
                });
                self.mounts.seen.len() - 1
            }
        };
        let seen = &mut self.mounts.seen[i];
        let mut boosted = false;
        let mut horse_flags = None;
        if raw.id == cb::id::ENTITY_UPDATE_ATTRIBUTES {
            let p: cb::EntityUpdateAttributes = raw.decode_as()?;
            for a in &p.properties {
                let mut mods = ghast_physics::attribute::Modifiers::default();
                for m in &a.modifiers {
                    mods.insert(m.uuid.as_u128(), m.amount, m.operation as u8);
                }
                match &*a.key {
                    "minecraft:generic.movement_speed" => seen.speed = mods.value(a.value),
                    "minecraft:horse.jump_strength" => seen.jump = mods.value(a.value),
                    _ => {}
                }
            }
        } else {
            // Pig: saddle 16, boost time 17; strider: boost time 16, saddle 18; the horse
            // family: horse flags 16 (bit 4: saddled).
            let (saddle, boost) = match kind {
                MountKind::Pig => (16, 17),
                MountKind::Strider => (18, 16),
                _ => (16, u8::MAX),
            };
            let p: cb::EntityMetadata = raw.decode_as()?;
            for e in &p.metadata {
                match (&e.value, kind.is_horse_family()) {
                    (V::Byte(b), true) if e.key == saddle => {
                        seen.saddled = b & 4 != 0;
                        horse_flags = Some(*b as u8);
                    }
                    (V::Boolean(b), false) if e.key == saddle => seen.saddled = *b,
                    // onTrackedDataSet(BOOST_TIME): every entry starts a boost.
                    (V::VarInt(v), false) if e.key == boost => {
                        seen.boost = Some(*v);
                        boosted = true;
                    }
                    _ => {}
                }
            }
        }
        let (speed, jump, saddled, boost) = (seen.speed, seen.jump, seen.saddled, seen.boost);
        let target = if riding {
            mount_mut(&mut self.ride).map(|m| &mut m.mount)
        } else {
            self.mounts.seen[i].shadow.as_mut()
        };
        if let Some(m) = target {
            m.speed_attribute = speed;
            m.jump_attribute = jump;
            m.saddled = saddled;
            if let Some(f) = horse_flags {
                // The horse flags: the saddle and the rearing bit (32).
                m.server_horse_flags(f);
            }
            if boosted {
                m.boost(boost.unwrap_or(0));
            }
        }
        Ok(())
    }

    /// The server's moves of the living mount we ride (followed only when the server moves it)
    /// and its removal.
    #[cold]
    #[inline(never)]
    fn mount_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let Some(r) = mount_mut(&mut self.ride) else {
            return Ok(());
        };
        let m = &mut r.mount;
        match raw.id {
            cb::id::ENTITY_TELEPORT => {
                let p: cb::EntityTeleport = raw.decode_as()?;
                if p.entity_id == r.id {
                    m.server_teleport([p.x, p.y, p.z], p.yaw, p.pitch, p.on_ground);
                }
            }
            cb::id::REL_ENTITY_MOVE => {
                let p: cb::RelEntityMove = raw.decode_as()?;
                if p.entity_id == r.id {
                    m.server_update(Some([p.d_x, p.d_y, p.d_z]), None, p.on_ground);
                }
            }
            cb::id::ENTITY_MOVE_LOOK => {
                let p: cb::EntityMoveLook = raw.decode_as()?;
                if p.entity_id == r.id {
                    m.server_update(
                        Some([p.d_x, p.d_y, p.d_z]),
                        Some((p.yaw, p.pitch)),
                        p.on_ground,
                    );
                }
            }
            cb::id::ENTITY_LOOK => {
                let p: cb::EntityLook = raw.decode_as()?;
                if p.entity_id == r.id {
                    m.server_update(None, Some((p.yaw, p.pitch)), p.on_ground);
                }
            }
            cb::id::ENTITY_HEAD_ROTATION => {
                let p: cb::EntityHeadRotation = raw.decode_as()?;
                if p.entity_id == r.id {
                    m.server_head_yaw(p.head_yaw);
                }
            }
            cb::id::ENTITY_DESTROY => {
                let p: cb::EntityDestroy = raw.decode_as()?;
                if p.entity_ids.contains(&r.id) {
                    self.ride = None;
                    self.update_slow();
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A mob spawn of a mount type: the mob as the client watches it from now on (its spawn
    /// position, angle bytes and velocity), replacing what an earlier entity of that id left.
    #[cold]
    #[inline(never)]
    fn mount_spawn(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_physics::v1_16_5::Mount;
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let p: cb::SpawnEntityLiving = raw.decode_as()?;
        let Some(t) = self.entities.as_ref() else {
            return Ok(());
        };
        let id = p.entity_id;
        self.mounts
            .seen
            .retain(|a| a.id != id && t.get(a.id).is_some());
        let Some(kind) = t.get(id).and_then(mount_kind) else {
            return Ok(());
        };
        // onMobSpawn: `byte * 360 / 256.0F`; body and head from the head byte.
        let deg = |b: i8| f32::from(b) * 360.0 / 256.0;
        let mut m = Mount::watched(
            kind,
            [p.x, p.y, p.z],
            deg(p.yaw),
            deg(p.pitch),
            deg(p.head_pitch),
        );
        m.spawn_velocity(p.velocity.x, p.velocity.y, p.velocity.z);
        self.mounts.seen.push(MountSeen16 {
            id,
            speed: kind.default_speed(),
            jump: kind.default_jump(),
            saddled: false,
            boost: None,
            shadow: Some(m),
        });
        Ok(())
    }

    /// The server's moves, looks and head turns of the mounts the client watches (not the one we
    /// ride: [`Sim16::mount_packet`]), and their removal.
    #[cold]
    #[inline(never)]
    fn watched_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let ridden = self.ride.as_ref().map(|r| r.id());
        if raw.id == cb::id::ENTITY_DESTROY {
            let p: cb::EntityDestroy = raw.decode_as()?;
            self.mounts.seen.retain(|a| !p.entity_ids.contains(&a.id));
            return Ok(());
        }
        let id = ghast_protocol::Reader::new(&raw.body).read_varint()?;
        if ridden == Some(id) {
            return Ok(());
        }
        let Some(m) = self
            .mounts
            .seen
            .iter_mut()
            .find(|a| a.id == id)
            .and_then(|a| a.shadow.as_mut())
        else {
            return Ok(());
        };
        match raw.id {
            cb::id::ENTITY_TELEPORT => {
                let p: cb::EntityTeleport = raw.decode_as()?;
                m.server_teleport([p.x, p.y, p.z], p.yaw, p.pitch, p.on_ground);
            }
            cb::id::REL_ENTITY_MOVE => {
                let p: cb::RelEntityMove = raw.decode_as()?;
                m.server_update(Some([p.d_x, p.d_y, p.d_z]), None, p.on_ground);
            }
            cb::id::ENTITY_MOVE_LOOK => {
                let p: cb::EntityMoveLook = raw.decode_as()?;
                m.server_update(
                    Some([p.d_x, p.d_y, p.d_z]),
                    Some((p.yaw, p.pitch)),
                    p.on_ground,
                );
            }
            cb::id::ENTITY_LOOK => {
                let p: cb::EntityLook = raw.decode_as()?;
                m.server_update(None, Some((p.yaw, p.pitch)), p.on_ground);
            }
            cb::id::ENTITY_HEAD_ROTATION => {
                let p: cb::EntityHeadRotation = raw.decode_as()?;
                m.server_head_yaw(p.head_yaw);
            }
            _ => {}
        }
        Ok(())
    }

    /// `onPlayerPositionLook`: a riding player leaves its vehicle before the teleport
    /// (`method_29239`; the server's set-passengers comes later).
    #[cold]
    #[inline(never)]
    fn teleport_off(&mut self) {
        let Some(id) = self.ride.as_ref().map(|r| r.id()) else {
            return;
        };
        log::debug!("teleported off vehicle {id}");
        if let Some(t) = self.entities.as_mut() {
            t.self_dismounted(id);
        }
        if matches!(self.ride.as_deref(), Some(Ride16::Boat(_))) {
            self.park(PARK_BETWEEN_TICKS);
        } else {
            unmount(&mut self.ride, &mut self.mounts);
            self.ride = None;
        }
        self.update_slow();
    }

    /// The server's moves of the boat we ride (followed only while another passenger sits in
    /// front: the client then does not move it).
    #[cold]
    #[inline(never)]
    fn boat_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let Some(r) = boat_mut(&mut self.ride) else {
            return Ok(());
        };
        let b = &mut r.boat;
        match raw.id {
            cb::id::ENTITY_TELEPORT => {
                let p: cb::EntityTeleport = raw.decode_as()?;
                if p.entity_id == r.id {
                    b.server_teleport([p.x, p.y, p.z], p.yaw, p.pitch, p.on_ground);
                }
            }
            cb::id::REL_ENTITY_MOVE => {
                let p: cb::RelEntityMove = raw.decode_as()?;
                if p.entity_id == r.id {
                    b.server_update(Some([p.d_x, p.d_y, p.d_z]), None, p.on_ground);
                }
            }
            cb::id::ENTITY_MOVE_LOOK => {
                let p: cb::EntityMoveLook = raw.decode_as()?;
                if p.entity_id == r.id {
                    b.server_update(
                        Some([p.d_x, p.d_y, p.d_z]),
                        Some((p.yaw, p.pitch)),
                        p.on_ground,
                    );
                }
            }
            cb::id::ENTITY_LOOK => {
                let p: cb::EntityLook = raw.decode_as()?;
                if p.entity_id == r.id {
                    b.server_update(None, Some((p.yaw, p.pitch)), p.on_ground);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A tick on the living mount we ride (`ghast_physics::v1_16_5::tick_mount`). On the client's
    /// own dismount (sneak) the player ticks in the same tick when it comes after the mount in
    /// the client world's order.
    #[cold]
    #[inline(never)]
    fn mount_tick(&mut self, input: &ghast_physics::TickInput) {
        let Some(r) = mount_mut(&mut self.ride) else {
            return;
        };
        let around = ghast_physics::v1_16_5::Surroundings::new()
            .with_entities(&self.around.boxes)
            .with_others(&self.around.others);
        let still = ghast_physics::v1_16_5::tick_mount(
            &mut self.player,
            &mut self.ext,
            &mut r.mount,
            &around,
            input,
            &self.world,
            &mut self.packets,
        );
        let id = r.id;
        // The tracker's client view of the mount is ours.
        if let Some(t) = self.entities.as_mut() {
            mount_view(t, id, &r.mount);
        }
        if !still {
            log::debug!("got off mount {id} (sneak)");
            unmount(&mut self.ride, &mut self.mounts);
            self.mounts.left = Some(id);
            // stopRiding: the client's copy of the mount no longer lists us (the server's
            // set-passengers comes later), so it follows the server's moves again.
            if let Some(t) = self.entities.as_mut() {
                t.self_dismounted(id);
            }
            let after = self
                .entities
                .as_ref()
                .is_some_and(|t| t.ticks_before_self(id));
            if after {
                ghast_physics::v1_16_5::tick_ext(
                    &mut self.player,
                    &mut self.ext,
                    &around,
                    input,
                    &self.world,
                    &mut self.packets,
                );
            }
        }
    }

    /// The player left the boat it drove: the boat stays where it is on the client.
    fn park(&mut self, in_tick: i64) {
        if let Some(Ride16::Boat(r)) = self.ride.take().map(|b| *b) {
            let b = r.boat.bb;
            self.parked = Some(Parked16 {
                id: r.id,
                pos: r.boat.pos,
                bb: [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
                tracked: self.entities.as_ref().and_then(|t| t.client_position(r.id)),
            });
            let mut boat = r.boat;
            boat.leave();
            self.left_boat = Some(Box::new(LeftBoat16 {
                id: r.id,
                tick: self.piston_time.wrapping_add(in_tick),
                boat,
            }));
        }
    }

    /// `set_passengers` (boarding / leaving a boat) and `vehicle_move` (the server's correction
    /// of the boat we control).
    #[cold]
    #[inline(never)]
    fn vehicle_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        if raw.id == cb::id::VEHICLE_MOVE {
            if let Some(m) = mount_mut(&mut self.ride) {
                let p: cb::VehicleMove = raw.decode_as()?;
                if let Some(ghast_physics::Packet::MoveVehicle {
                    pos,
                    yaw,
                    pitch,
                    on_ground,
                }) = m.mount.server_move([p.x, p.y, p.z], p.yaw, p.pitch)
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
                    // The client view's copy of it moved with it.
                    let (id, b) = (m.id, m.mount.bb);
                    if let Some(t) = self.entities.as_mut() {
                        t.client_pushed(
                            id,
                            pos,
                            [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
                            on_ground,
                        );
                    }
                }
                return Ok(());
            }
            if let Some(r) = boat_mut(&mut self.ride)
                && r.boat.controlled()
            {
                let p: cb::VehicleMove = raw.decode_as()?;
                if let ghast_physics::Packet::MoveVehicle {
                    pos,
                    yaw,
                    pitch,
                    on_ground,
                } = r.boat.server_move([p.x, p.y, p.z], p.yaw, p.pitch)
                {
                    self.reply = Some(Outbound::VehicleMove {
                        pos: Vec3::new(pos[0], pos[1], pos[2]),
                        yaw,
                        pitch,
                        on_ground,
                    });
                    // The client view's copy of it moved with it.
                    let (id, b) = (r.id, r.boat.bb);
                    if let Some(t) = self.entities.as_mut() {
                        t.client_pushed(
                            id,
                            pos,
                            [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
                            on_ground,
                        );
                    }
                }
            }
            return Ok(());
        }
        let p: cb::SetPassengers = raw.decode_as()?;
        let me = self.rt.own_id;
        let on = p.passengers.contains(&me);
        let seat = p.passengers.iter().position(|&v| v == me);
        if on {
            // Entity.startRiding (every listing starts the ride again): the standing pose.
            self.player.start_riding();
        }
        let riding_it =
            matches!(self.ride.as_deref(), Some(Ride16::Boat(r)) if r.id == p.entity_id);
        let in_cart = matches!(self.ride.as_deref(), Some(Ride16::Cart(c)) if c.id == p.entity_id);
        let on_mount =
            matches!(self.ride.as_deref(), Some(Ride16::Mount(m)) if m.id == p.entity_id);
        if self.mounts.left == Some(p.entity_id) {
            self.mounts.left = None;
        }
        if !on && on_mount {
            log::debug!("left mount {}", p.entity_id);
            unmount(&mut self.ride, &mut self.mounts);
            self.update_slow();
            return Ok(());
        }
        if on && !on_mount && !riding_it && !in_cart && self.board_mount(p.entity_id) {
            return Ok(());
        }
        if on && !riding_it && !in_cart {
            // A minecart: where the server has it (the client's interpolation of a cart at rest
            // ends there), the rotation it last sent.
            let cart = self.entities.as_ref().and_then(|t| {
                let e = t.get(p.entity_id)?;
                (ghast_entity::v1_16_5::info(e.entity_type())?.name == "minecart").then(|| {
                    ghast_physics::v1_16_5::Minecart::new(e.position(), e.yaw(), e.pitch())
                })
            });
            if let Some(cart) = cart {
                let pl = &mut self.player;
                pl.pose = ghast_physics::v1_16_5::Pose::Standing;
                let [x, y, z] = pl.pos;
                pl.set_position(x, y, z);
                log::debug!("in minecart {}", p.entity_id);
                self.parked = None;
                self.ride = Some(Box::new(Ride16::Cart(Cart16 {
                    id: p.entity_id,
                    cart,
                })));
                self.update_slow();
                return Ok(());
            }
        }
        if !on && in_cart {
            log::debug!("left minecart {}", p.entity_id);
            self.ride = None;
            self.update_slow();
            return Ok(());
        }
        if on && riding_it {
            // The passengers changed: our seat, and whether we still drive it.
            if let (Some(r), Some(i)) = (boat_mut(&mut self.ride), seat) {
                r.boat.set_seat(i, p.passengers.len());
            }
        } else if on {
            // startRiding a boat the client knows: its client position, rotation and
            // interpolation; a boat we drove before keeps its turn. Other vehicles: not
            // simulated (the walking tick goes on).
            let parked = self.parked.filter(|k| k.id == p.entity_id);
            let left = self.left_boat.take().filter(|l| l.id == p.entity_id);
            let now = self.piston_time;
            let pushes = &self.around.boat_pushes;
            let boat = self.entities.as_ref().and_then(|t| {
                let e = t.get(p.entity_id)?;
                let is_boat = matches!(e.entity_type(), ghast_entity::EntityType::Registry(6));
                if !is_boat {
                    return None;
                }
                let mut b = match left {
                    // Left and boarded again with no tick between: as it was.
                    Some(l) if l.tick == now => l.boat,
                    _ => {
                        let (pos, bb) = view(t, parked, p.entity_id);
                        let pos = pos.unwrap_or(e.position());
                        let lerp = t.client_interpolation(p.entity_id);
                        let rot = lerp.map_or([e.yaw(), 0.0], |l| l.rot);
                        let mut b = ghast_physics::v1_16_5::Boat::new(pos, rot[0], rot[1]);
                        // Its box as the client holds it (moved as a whole by its last move).
                        if let Some(bb) = bb {
                            b.bb = aabb(bb);
                        }
                        // Its server position (ours while we drove it, see
                        // `client_vehicle_moved`) and its interpolation.
                        let tracked = e.position();
                        match lerp {
                            Some(l) => b.set_interpolation(
                                l.target,
                                l.target_rot[0],
                                l.target_rot[1],
                                i32::from(l.steps),
                                tracked,
                            ),
                            None => b.set_interpolation(pos, rot[0], rot[1], 0, tracked),
                        }
                        if let Some(l) = left {
                            b.set_turn(l.boat.yaw_velocity(), l.boat.paddles());
                        }
                        // Its last tick pushed us (an empty boat takes the opposite push).
                        if let Some(&(_, [dx, dz])) = pushes.iter().find(|q| q.0 == pos) {
                            b.vel = [0.0 + dx, 0.0, 0.0 + dz];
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
                    self.parked = None;
                    self.ride = Some(Box::new(Ride16::Boat(BoatRide16 {
                        id: p.entity_id,
                        boat,
                    })));
                }
                None => log::debug!(
                    "riding {} (not simulated: no entity tracking or not a boat)",
                    p.entity_id
                ),
            }
        } else if !on && riding_it {
            log::debug!("left boat {}", p.entity_id);
            self.park(PARK_BETWEEN_TICKS);
        }
        self.update_slow();
        Ok(())
    }

    /// A rocket spawn, removal or entity data: decoded only when it can concern us.
    #[cold]
    #[inline(never)]
    fn rocket_packet(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        match raw.id {
            cb::id::SPAWN_ENTITY => {
                let p: cb::SpawnEntity = raw.decode_as()?;
                // ClientWorld.addEntity: an entity with the same id leaves the world first.
                self.drop_rocket(p.entity_id);
                if p.r#type == FIREWORK_ROCKET_16 {
                    if self.glide.pending.len() >= MAX_PENDING_ROCKETS_16 {
                        self.glide.pending.remove(0);
                    }
                    self.glide.pending.push((p.entity_id, [p.x, p.y, p.z]));
                }
            }
            cb::id::ENTITY_DESTROY => {
                let p: cb::EntityDestroy = raw.decode_as()?;
                for &id in &p.entity_ids {
                    self.drop_rocket(id);
                }
            }
            _ => {}
        }
        self.update_slow();
        Ok(())
    }

    fn drop_rocket(&mut self, id: i32) {
        self.glide.pending.retain(|r| r.0 != id);
        self.glide.rockets.retain(|r| r.id != id);
    }

    /// The join / respawn packet's dimension type and seed (a new client world).
    fn new_world(&mut self, dimension: &ghast_protocol::nbt::RawNbt, seed: i64) {
        self.ext.ultrawarm = dimension_flag(dimension, "ultrawarm").unwrap_or(false);
        self.rt.sky = dimension_flag(dimension, "has_skylight").unwrap_or(true);
        self.rt.seed = seed;
        self.update_slow();
    }

    /// `World.hasRain(pos)` without the height map: the level rains (gradient above 0.2), the
    /// dimension has sky light and the biome at the block (`VoronoiBiomeAccessType`, the
    /// dimension type the client decodes from the packet) rains there: precipitation `rain`
    /// and a base temperature of at least 0.15. A biome the world does not keep counts as
    /// raining; vanilla reads plains in a column it does not have.
    fn rains_at(&self, x: i32, y: i32, z: i32) -> bool {
        // `getRainGradient > 0.2` (false for a NaN gradient too).
        let raining = self.rt.rain_level.partial_cmp(&0.2) == Some(std::cmp::Ordering::Greater);
        if !raining || !self.rt.sky {
            return false;
        }
        let [qx, qy, qz] = voronoi_cell(self.rt.seed, x, y, z);
        let id = match self.world.column(qx >> 2, qz >> 2) {
            None => Some(1),
            Some(c) => match c.biomes() {
                ghast_world::Biomes::Cells(b) => {
                    let i = (qy.clamp(0, 63) << 4 | (qz & 3) << 2 | (qx & 3)) as usize;
                    Some(b[i])
                }
                _ => None,
            },
        };
        let Some(id) = id else {
            return true;
        };
        ghast_data::v1_16_5::biome(id)
            .is_none_or(|b| b.precipitation == "rain" && b.temperature >= 0.15)
    }

    /// `isTouchingWaterOrRain()` of the player as it is now.
    fn wet(&self) -> bool {
        use ghast_physics::v1_16_5 as phys;
        let p = &self.player;
        if p.touching_water {
            return true;
        }
        let (bx, bz) = (p.pos[0].floor() as i32, p.pos[2].floor() as i32);
        let (feet, head) = (p.pos[1].floor() as i32, p.bb.max_y.floor() as i32);
        // The physics checks both blocks against one flag: keep only the raining ones.
        let mut q = *p;
        match (self.rains_at(bx, feet, bz), self.rains_at(bx, head, bz)) {
            (false, false) => return false,
            (true, true) => {}
            (true, false) => q.bb.max_y = q.pos[1],
            (false, true) => q.pos[1] = q.bb.max_y,
        }
        phys::in_water_or_rain(&q, &self.world, true)
    }

    /// The riptide part of the key handling, before the tick: follows the use of a riptide
    /// trident and launches on its release (`TridentItem.onStoppedUsing`).
    fn riptide_use(&mut self, input: &ghast_physics::TickInput, out: &[Outbound]) {
        let age = self.player.age;
        let hands = self
            .rt
            .held
            .hands
            .get()
            .map(|h| if h.2 == age { (h.0, h.1) } else { (0, false) });
        match (self.rt.using, input.using_item) {
            (None, true) => {
                // The hands start with the main hand, then the off hand.
                let hand = if hands[0].1 { hands[0] } else { hands[1] };
                self.rt.using = Some(hand.0);
                self.rt.use_ticks = 0;
            }
            (Some(level), false) => {
                self.rt.using = None;
                // A release (the hands sent `release_use_item`); a use cut short otherwise (a
                // slot change, ...) launches nothing.
                let released = out.iter().rev().any(|o| {
                    matches!(
                        o,
                        Outbound::Dig {
                            status: crate::common::DigStatus::ReleaseUseItem,
                            ..
                        }
                    )
                });
                if released && level > 0 && self.rt.use_ticks >= 10 && self.wet() {
                    let boxes = self.launch_boxes();
                    let around = ghast_physics::v1_16_5::Surroundings::new().with_entities(&boxes);
                    ghast_physics::v1_16_5::riptide(
                        &mut self.player,
                        &mut self.ext,
                        &around,
                        &self.world,
                        level,
                        input.yaw,
                        input.pitch,
                    );
                }
            }
            _ => {}
        }
    }

    /// The boxes of the entities the player collides with before any entity ticks (the key
    /// handling's launch move).
    fn launch_boxes(&self) -> Vec<ghast_physics::math::Aabb> {
        let Some(t) = self.entities.as_ref() else {
            return Vec::new();
        };
        let w = &self.world;
        t.iter()
            .filter(|e| entity_bits(e) & COLLIDES != 0 && t.client_alive(e.id()))
            .filter_map(|e| {
                let (pos, b) = view(t, self.parked, e.id());
                let pos = pos?;
                w.is_column_loaded((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4)
                    .then(|| b.map(aabb))
                    .flatten()
            })
            .collect()
    }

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
    fn tracker(c: ghast_entity::Config) -> ghast_entity::v1_16_5::Tracker {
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
    fn tick_tracked(&mut self, pose: &mut Pose) {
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
        if self.around.after.is_empty() {
            return;
        }
        let p = &mut self.player;
        for (rank, pusher) in &self.around.after {
            let push = ghast_physics::v1_16_5::push_by_with(p, self.filed_pos, &self.world, pusher);
            if let Some(v) = push
                && !self.mounts.seen.is_empty()
                && let Some(t) = self.entities.as_ref()
            {
                watched_mount_pushed(&mut self.mounts, t, *rank, v);
            }
        }
        self.around.after.clear();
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
    fn entities_around(&mut self) {
        let parked = self.parked;
        let left = self.mounts.left;
        let vehicle = self.ride.as_ref().map(|r| r.id());
        let a = &mut self.around;
        a.boxes.clear();
        a.after.clear();
        a.before.clear();
        a.riders.clear();
        if !a.boat_pushes.is_empty() || !a.empty_boats_after.is_empty() {
            a.boat_pushes.clear();
            a.empty_boats_after.clear();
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
        for e in t.iter() {
            let bits = entity_bits(e);
            if bits == 0 {
                continue;
            }
            any = true;
            if bits & (PUSH_LIVING | PUSH_BOAT) != 0
                && e.vehicle().is_some()
                && let (Some(q), Some(b)) = view(t, parked, e.id())
            {
                a.riders.push((e.id(), e.vehicle().unwrap_or(0), q, b));
            }
            if bits & COLLIDES == 0 || t.ticks_before_self(e.id()) || vehicle == Some(e.id()) {
                continue;
            }
            let (vp, vb) = view(t, parked, e.id());
            if let Some(b) = vb
                && near(&b, &at, m)
                && t.client_alive(e.id())
                && vp
                    .is_some_and(|q| loaded((q[0].floor() as i32) >> 4, (q[2].floor() as i32) >> 4))
            {
                a.boxes.push(aabb(b));
            }
        }
        t.self_filed(self.filed_pos);
        // A shulker a piston moved pushes from there (its tick pushes before it sits back).
        let mut shulkers: Vec<(i32, [f64; 3], [f64; 6])> = Vec::new();
        if std::mem::take(&mut self.piston_moved_shulker) {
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
            let before = t.ticks_before_self(id);
            let (Some(pos), Some(b)) = view(t, parked, id) else {
                continue;
            };
            if vehicle == Some(id) {
                continue;
            }
            if bits & COLLIDES != 0
                && before
                && near(&b, &at, m)
                && t.client_alive(id)
                && loaded((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4)
            {
                a.boxes.push(aabb(b));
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
        let p = &mut self.player;
        for (rank, pusher) in &a.before {
            let push = ghast_physics::v1_16_5::push_by_with(p, self.filed_pos, &self.world, pusher);
            if let Some(v) = push
                && !self.mounts.seen.is_empty()
            {
                watched_mount_pushed(&mut self.mounts, t, *rank, v);
            }
        }
    }

    /// `entity_metadata` for our own entity (read once a riptide trident was held): the living
    /// entity flags (index 7), whose bit 4 is the riptide spin.
    fn own_metadata(&mut self, raw: &RawPacket) -> Result<(), SimError> {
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
                // PlayerEntity.ABSORPTION_AMOUNT (its first entry: 14).
                (14, V::Float(a)) => {
                    self.absorption = *a;
                    self.absorption_dirty = true;
                }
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

    /// A pending rocket's entity data: the shooter id (index 8, `OptionalInt` as id + 1) names
    /// us: the rocket is attached.
    #[cold]
    #[inline(never)]
    fn rocket_metadata(&mut self, raw: &RawPacket, id: i32) -> Result<(), SimError> {
        use ghast_protocol::defs::p754::types::EntityMetadataValue as V;
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let p: cb::EntityMetadata = raw.decode_as()?;
        let shooter = p.metadata.iter().find_map(|e| match (e.key, &e.value) {
            (8, V::OptVarInt(v)) => Some(*v),
            _ => None,
        });
        let Some(v) = shooter else { return Ok(()) };
        let Some(k) = self.glide.pending.iter().position(|r| r.0 == id) else {
            return Ok(());
        };
        let (rid, pos) = self.glide.pending.remove(k);
        if v != 0 && v - 1 == self.rt.own_id {
            let w = &self.world;
            let filed =
                w.is_column_loaded((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4);
            self.glide.rockets.push(Rocket16 {
                id: rid,
                pos,
                filed,
                before: false,
            });
            log::debug!("firework rocket {rid} attached to us");
        }
        self.update_slow();
        Ok(())
    }

    /// The other entities of the client world the riptide spin can touch, with their boxes
    /// when the player ticks (before their own tick for the ones that tick after it).
    fn spin_contacts(&mut self, before: bool) {
        let Some(t) = self.entities.as_ref() else {
            return;
        };
        let w = &self.world;
        for e in t.iter() {
            let id = e.id();
            if t.ticks_before_self(id) != before || t.is_spectator(e) {
                continue;
            }
            let (Some(pos), Some(b)) = view(t, self.parked, id) else {
                continue;
            };
            if !w.is_column_loaded((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4) {
                continue;
            }
            let living = matches!(e.entity_type(), ghast_entity::EntityType::Player)
                || e.class() == ghast_entity::EntityClass::Mob;
            self.around
                .others
                .push(ghast_physics::v1_16_5::OtherEntity::new(aabb(b), living));
        }
    }

    /// The tick with entities around and / or the extension state.
    #[inline(never)]
    fn slow_tick(&mut self, input: &ghast_physics::TickInput, out: &[Outbound]) {
        // The key handling (before the entities tick): the riptide launch.
        if self.rt.using.is_some() || input.using_item {
            self.riptide_use(input, out);
        }
        self.around.others.clear();
        let spinning = self.ext.riptide_ticks > 0;
        if spinning {
            // The ones after the player, before the tracker ticks them.
            self.spin_contacts(false);
        }
        if self.entities.is_some() {
            self.entities_around();
        }
        if spinning {
            self.spin_contacts(true);
        }
        if !self.glide.rockets.is_empty() {
            // The rockets that tick before us (after the pushes of the entities before us).
            self.order_rockets();
            self.tick_rockets(true, input.yaw, input.pitch);
        }
        if let Some(r) = self.ride.as_deref() {
            match r {
                Ride16::Boat(_) => self.ride_tick(input),
                Ride16::Cart(_) => self.cart_tick(input),
                Ride16::Mount(_) => self.mount_tick(input),
            }
            if !self.pistons.is_empty() {
                self.tick_piston_blocks();
            }
            self.update_slow();
            return;
        }
        let around = ghast_physics::v1_16_5::Surroundings::new()
            .with_entities(&self.around.boxes)
            .with_others(&self.around.others);
        if !self.pistons.is_empty() {
            if let Some(r) = &mut self.rec {
                r.note_once("moving pistons not representable");
            }
            // The player's half: the moving blocks tick after every entity
            // ([`Sim16::tick_piston_phase`], from `tick_entities`).
            ghast_physics::v1_16_5::tick_player_among_pistons(
                &mut self.player,
                &mut self.ext,
                &around,
                input,
                &self.world,
                &self.pistons,
                &mut self.packets,
            );
        } else if self.ext.is_inert() {
            ghast_physics::v1_16_5::tick_in(
                &mut self.player,
                &around,
                input,
                &self.world,
                &mut self.packets,
            );
        } else {
            ghast_physics::v1_16_5::tick_ext(
                &mut self.player,
                &mut self.ext,
                &around,
                input,
                &self.world,
                &mut self.packets,
            );
        }
        if self.rt.using.is_some() {
            self.rt.use_ticks += 1;
        }
        self.update_slow();
    }

    /// `block_action`: a piston's block event runs the client's piston (the block at the
    /// position handles it).
    fn block_action(&mut self, raw: &RawPacket) -> Result<(), SimError> {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let p: cb::BlockAction = raw.decode_as()?;
        self.piston_edits.clear();
        self.pistons.block_event(
            &self.world,
            [p.location.x, p.location.y, p.location.z],
            p.byte1,
            p.byte2,
            &mut self.piston_edits,
        );
        // The client's shape updates of the writes are in the edits; a kind the model does not
        // cover is flagged.
        if self.pistons.take_unmodelled() {
            self.piston_uncertain_at = Some(self.player.age);
        }
        self.apply_piston_edits();
        Ok(())
    }

    /// The block-entity half of the client tick (after every entity): the moving blocks advance
    /// and push the player and the other entities the client world holds (the client moves its
    /// copies itself; they interpolate on toward the server's positions), whose piston moves
    /// collide with the solid entities as they are at that moment.
    #[cold]
    #[inline(never)]
    fn tick_piston_phase(&mut self, pose: &mut Pose) {
        use ghast_physics::v1_16_5 as phys;
        // (search order, id, a shulker, the entity)
        type Other = (
            (i32, i32, i32, u32),
            i32,
            bool,
            ghast_physics::v1_16_5::PistonEntity,
        );
        let mut others: Vec<Other> = Vec::new();
        let mut player_order = None;
        let mut unmodelled = false;
        if let Some(t) = self.entities.as_ref() {
            let parked = self.parked;
            let me = t.self_id();
            player_order = me.and_then(|id| t.search_order(id));
            for e in t.iter() {
                let id = e.id();
                if Some(id) == me {
                    continue;
                }
                // `getOtherEntities` finds what the client world's sections hold.
                let Some(order) = t.search_order(id) else {
                    continue;
                };
                let (Some(pos), Some(b)) = view(t, parked, id) else {
                    continue;
                };
                let bb = aabb(b);
                if parked.is_some_and(|k| k.id == id) {
                    // The boat we left: its client copy is ours, not the tracker's.
                    unmodelled |= self.pistons.touches(&bb);
                    continue;
                }
                let Some(name) = type_name(e) else {
                    continue;
                };
                let player = e.entity_type() == ghast_entity::EntityType::Player;
                let living =
                    player || e.class() == ghast_entity::EntityClass::Mob || name == "armor_stand";
                let alive = t.client_alive(id);
                let spectator = t.is_spectator(e);
                let marker =
                    name == "armor_stand" && e.metadata().byte(14).is_some_and(|f| f & 0x10 != 0);
                // `HorseBaseEntity.isPushable`: not while ridden.
                let ridden_horse = (name.ends_with("horse")
                    || matches!(name, "donkey" | "mule" | "llama" | "trader_llama"))
                    && !e.passengers().is_empty();
                let pushable = alive
                    && !spectator
                    && !ridden_horse
                    && phys::pushable(name, living)
                    && !(living && phys::climbing_at(&self.world, pos));
                let carry = self
                    .piston_carry
                    .iter()
                    .find(|c| c.0 == id)
                    .map_or_else(Default::default, |c| c.1);
                let pe = phys::PistonEntity {
                    bb,
                    pos,
                    on_ground: t.client_on_ground(id).unwrap_or(false),
                    step_height: phys::step_height(name, living),
                    moved: !spectator && !marker,
                    collidable: alive && phys::collides(name),
                    pushable,
                    hits_pushable: phys::hits_pushable(name),
                    living,
                    section: [order.0, order.2, order.1],
                    carry,
                };
                others.push((order, id, name == "shulker", pe));
            }
        }
        others.sort_by_key(|c| c.0);
        let rank = player_order.map_or(others.len(), |o| others.iter().filter(|c| c.0 < o).count());
        let mut list: Vec<phys::PistonEntity> = others.iter().map(|c| c.3).collect();
        let around = phys::Surroundings::new();
        self.piston_edits.clear();
        self.pistons.tick_after_entities_among(
            &mut self.player,
            &mut self.ext,
            &around,
            &mut list,
            phys::PlayerPlace {
                rank,
                // Where its tick left it (`checkEntityChunkPos`).
                section: {
                    let f = |v: f64| ghast_physics::math::floor(v) >> 4;
                    let p = self.filed_pos;
                    [f(p[0]), f(p[1]).clamp(0, 15), f(p[2])]
                },
            },
            &self.world,
            self.piston_time,
            &mut self.piston_edits,
        );
        // The client's own moves of its entity copies.
        if let Some(t) = self.entities.as_mut() {
            for ((_, id, shulker, before), after) in others.iter().zip(&list) {
                if after.carry != before.carry {
                    match self.piston_carry.iter_mut().find(|c| c.0 == *id) {
                        Some(c) => c.1 = after.carry,
                        None => self.piston_carry.push((*id, after.carry)),
                    }
                }
                if after.bb != before.bb
                    || after.pos != before.pos
                    || after.on_ground != before.on_ground
                {
                    self.piston_moved_shulker |= *shulker && after.bb != before.bb;
                    let b = after.bb;
                    t.client_pushed(
                        *id,
                        after.pos,
                        [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
                        after.on_ground,
                    );
                }
            }
            if self.piston_carry.len() > 64 {
                self.piston_carry.retain(|c| t.get(c.0).is_some());
            }
        }
        // Not modelled: a client shape update of a kind the model does not cover; the boat we
        // left pushed by a piston.
        if unmodelled | self.pistons.take_unmodelled() {
            self.piston_uncertain_at = Some(self.player.age);
        }
        self.apply_piston_edits();
        sync_pose_16(pose, &self.player);
    }

    /// The moving blocks' tick while the player rides (they do not push it here).
    #[cold]
    #[inline(never)]
    fn tick_piston_blocks(&mut self) {
        self.piston_edits.clear();
        self.pistons
            .tick_blocks(&self.world, self.piston_time, &mut self.piston_edits);
        if self.pistons.take_unmodelled() {
            self.piston_uncertain_at = Some(self.player.age);
        }
        self.apply_piston_edits();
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
                .is_some_and(|s| s.block() == ghast_data::v1_16_5::Block::MOVING_PISTON)
        });
    }

    /// A sim with options (recording, Grim compatibility).
    pub(crate) fn with(opts: &SimOptions) -> Self {
        let mut s = Self::new();
        s.force_step_position = opts.force_step_position;
        s.entities = opts.entities.map(Self::tracker);
        s.teams = s.entities.is_some().then(Box::default);
        if let Some(n) = &opts.profile_name {
            s.profile_name = n.as_str().into();
        }
        if let Some(c) = opts.world {
            s.world = ghast_world::v1_16_5::World::new(c);
            s.block_entities = c.block_entities;
        }
        if opts.shared_chunks.is_some() {
            log::debug!("shared chunks are not used on 1.16.5; every section stays owned");
        }
        s.update_slow();
        if let Some(p) = opts.record.as_deref() {
            match crate::record::Recorder::create(p) {
                Ok(r) => s.rec = Some(r),
                Err(e) => log::warn!("cannot record to {}: {e}", p.display()),
            }
        }
        s
    }
}

impl WorldView for Sim16 {
    fn collisions(&self) -> (bool, bool) {
        (
            self.player.horizontal_collision,
            self.player.vertical_collision,
        )
    }

    fn piston_uncertain(&self) -> bool {
        self.piston_uncertain_at == Some(self.player.age)
    }

    fn column(&self, chunk_x: i32, chunk_z: i32) -> Option<&ghast_world::Column> {
        self.world.column(chunk_x, chunk_z)
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.is_column_loaded(chunk_x, chunk_z)
    }

    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.world.block_state(x, y, z).map(|s| u32::from(s.id()))
    }

    fn entities(&self) -> Option<&ghast_entity::Entities> {
        self.entities.as_deref()
    }

    fn loaded_columns(&self) -> usize {
        self.world.columns().len()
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
            &self.world,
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
            let hit = pick::pick(&self.world, eye, look, reach, held_block);
            return Crosshair::Block(block_hit(&hit, eye));
        }
        let t = pick::pick_target(
            &self.world,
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
            &self.world,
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
        }
        if self.rec.is_some() {
            self.record_vehicle_packet(raw);
        }
        use ghast_protocol::v1_16_5::play::clientbound as cb;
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
                self.prune_pistons();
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
                self.prune_pistons();
            }
            cb::id::EXPLOSION => {
                w.apply_explosion(&raw.decode_as()?);
                self.prune_pistons();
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
        self.glide.rockets.clear();
        self.glide.pending.clear();
        self.ride = None;
        self.mounts.seen.clear();
        self.rt.using = None;
        self.rt.held.hands.set([(0, false, -1); 2]);
        self.server_flags = None;
        self.absorption_dirty |= self.absorption != 0.0;
        self.absorption = 0.0;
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
        self.entities
            .as_ref()
            .map(|t| t.packet_ids().chain([cb::id::TEAMS]).collect())
            .unwrap_or_default()
    }

    #[inline(always)]
    fn tick_entities(&mut self, pose: &mut Pose) {
        // Without a tracker nothing ticks (`around` is only filled with one).
        if let Some(t) = self.entities.as_mut() {
            // checkEntityChunkPos right after the player's tick.
            t.self_filed(self.filed_pos);
            self.tick_tracked(pose);
            // The mount we ride: the client view's copy of it is where our tick left it.
            if let Some(Ride16::Mount(r)) = self.ride.as_deref()
                && let Some(t) = self.entities.as_mut()
            {
                mount_view(t, r.id, &r.mount);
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
        if !self.pistons.is_empty() && self.ride.is_none() {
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

    fn entities_mut(&mut self) -> Option<&mut ghast_entity::Entities> {
        self.entities.as_mut().map(|t| t.store_mut())
    }

    fn set_entity_push(&mut self, on: bool) {
        self.entity_push = on;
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
        if let Some(used) = crate::sim::place116::sent(&mut self.world, &player, p) {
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

    #[cfg(test)]
    fn set_player_pos(&mut self, p: Vec3) {
        self.player.set_position(p.x, p.y, p.z);
    }

    #[inline(always)]
    fn records_digs(&self) -> bool {
        true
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
            ghast_physics::v1_16_5::tick(&mut self.player, &input, &self.world, &mut self.packets);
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

impl Sim16 {
    /// [`Sim::hand_items`] after the item ids in the hands changed (out of the plain tick).
    #[cold]
    #[inline(never)]
    fn hands_changed(&mut self, hands: [Option<i32>; 2]) {
        self.mounts.hands = hands;
        if self.rec.is_some() {
            self.record_hands();
        }
        use ghast_physics::v1_16_5::MountKind;
        let (carrot, fungus) = (
            self.mounts.holds_stick(MountKind::Pig),
            self.mounts.holds_stick(MountKind::Strider),
        );
        if let Some(t) = self.entities.as_mut() {
            t.set_steering_items(carrot, fungus);
        }
        if let Some(m) = mount_mut(&mut self.ride) {
            m.mount.rider_holds_stick = self.mounts.holds_stick(m.mount.kind);
        }
    }
}

/// 1.16.5 clientbound packets a recording reads ([`Sim16::record_vehicle_packet`]).
const RECORDED_VEHICLE_PACKETS: [i32; 13] = {
    use ghast_protocol::v1_16_5::play::clientbound::id;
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

impl Sim16 {
    /// Recording: a clientbound packet of a living mount whose spawn the recording has (its
    /// minecraft-data name and wire body; the setup has our entity id), and the
    /// server's `vehicle_move` while we ride; the oracle's `entity_packet` event handles the
    /// same bytes.
    #[cold]
    #[inline(never)]
    fn record_vehicle_packet(&mut self, raw: &RawPacket) {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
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
            if matches!(self.ride.as_deref(), Some(Ride16::Mount(_))) {
                r.entity_packet(name, &raw.body);
            }
            return;
        }
        let Some(body) = crate::record::vehicle_packet_body(
            raw,
            cb::id::SET_PASSENGERS,
            cb::id::ENTITY_DESTROY,
            &mut r.vehicles,
            |id| {
                raw.id == cb::id::SPAWN_ENTITY_LIVING
                    && self
                        .entities
                        .as_ref()
                        .and_then(|t| t.get(id))
                        .and_then(mount_kind)
                        .is_some()
            },
        ) else {
            return;
        };
        r.entity_packet(name, &body);
        if raw.id == cb::id::SPAWN_ENTITY_LIVING {
            self.record_hands();
        }
    }

    /// Recording: the items in the hands (what steers a pig or strider).
    #[cold]
    #[inline(never)]
    fn record_hands(&mut self) {
        let Some(r) = self.rec.as_mut() else {
            return;
        };
        let name = |id: Option<i32>| {
            id.and_then(|i| u16::try_from(i).ok())
                .and_then(ghast_data::v1_16_5::Item::from_id)
                .map(|i| i.info().name)
        };
        r.hands_legacy(name(self.mounts.hands[0]), name(self.mounts.hands[1]));
    }

    /// Recording: one movement step (a ride the recording cannot replay is noted).
    #[cold]
    #[inline(never)]
    fn record_tick(&mut self, input: &ghast_physics::TickInput) {
        let Some(r) = self.rec.as_mut() else {
            return;
        };
        match self.ride.as_deref() {
            Some(Ride16::Boat(_) | Ride16::Cart(_)) => {
                r.note_once("riding a boat or minecart not representable");
            }
            Some(Ride16::Mount(m)) if !r.vehicles.contains(&m.id) => {
                r.note_once("riding a mount whose spawn was not recorded: not representable");
            }
            _ => {}
        }
        r.tick(
            input,
            &crate::record::state_1_16(&self.player),
            &self.packets,
        );
    }

    /// The hands as they are now, for a pig or strider we ride.
    #[cold]
    #[inline(never)]
    fn stick_hands(&mut self, inv: &ghast_inventory::Inventory) {
        let hands = [inv.held().map(|s| s.id()), inv.offhand().map(|s| s.id())];
        if self.mounts.hands != hands {
            self.hands_changed(hands);
        }
    }

    /// `acknowledge_player_digging` (`ClientPlayerInteractionManager.processPlayerActionResponse`):
    /// the server's state of the block replaces the client's when they differ, unless the server
    /// approved a start the client recorded; the player returns to where it was when the action
    /// was sent if the block would hold it. Oldest records go from 50 on.
    #[cold]
    #[inline(never)]
    fn action_answer(
        &mut self,
        p: &ghast_protocol::v1_16_5::play::clientbound::AcknowledgePlayerDigging,
    ) {
        use ghast_data::v1_16_5::BlockState;
        let pos = p.location;
        let at = u8::try_from(p.status)
            .ok()
            .and_then(|a| self.unacked.remove(pos, a));
        let state = u16::try_from(p.block)
            .ok()
            .and_then(BlockState::from_id)
            .unwrap_or(BlockState::AIR);
        let now = self
            .world
            .block_state(pos.x, pos.y, pos.z)
            .unwrap_or(BlockState::AIR);
        let start = p.status == crate::common::DigStatus::Start.id();
        if now != state && (at.is_none() || !p.successful || !start) {
            log::debug!(
                "dig answer {} ({}): {pos:?} {} back to the server's {}",
                p.status,
                if p.successful { "approved" } else { "refused" },
                now.block().name(),
                state.block().name()
            );
            self.world.set_block_state(pos.x, pos.y, pos.z, state);
            if let Some(at) = at
                && holds_player(state, pos, &self.player)
            {
                // Entity.updatePosition: the position and the previous position.
                self.player.set_position(at[0], at[1], at[2]);
                self.snapped = true;
            }
        }
        self.unacked.trim();
    }
}

impl Sim16 {
    /// `ClientPlayerInteractionManager.interactBlock` → `BlockItem.place` on the client, when its
    /// result is known exactly ([`crate::sim::predict::PlaceSent`]; the same rules as 26.x,
    /// with this version's blocks): the position and the state placed.
    fn plain_placement(
        &self,
        p: &crate::sim::predict::PlaceSent<'_>,
    ) -> Option<(BlockPos, ghast_data::v1_16_5::BlockState)> {
        use crate::common::GameMode;
        use ghast_data::v1_16_5::{Block, Item};
        // ItemStack.useOnBlock: adventure needs CanPlaceOn; spectators never place.
        if !matches!(p.game_mode, GameMode::Survival | GameMode::Creative) {
            return None;
        }
        let stack = p.held?;
        // BlockStateTag / BlockEntityTag (BlockItem.placeFromTag).
        if stack.nbt().is_some() {
            return None;
        }
        let item = Item::from_id(u16::try_from(stack.id()).ok()?)?;
        let block = Block::from_name(item.info().name)?;
        let state = if block.layout().state_count == 1 {
            block.default_state()
        } else if is_pillar_16(block) {
            // PillarBlock.getPlacementState: the axis of the clicked face.
            use crate::common::Face;
            let axis = match p.face {
                Face::Down | Face::Up => "y",
                Face::North | Face::South => "z",
                Face::West | Face::East => "x",
            };
            block
                .default_state()
                .with(ghast_data::v1_16_5::Property::Axis, axis)?
        } else {
            return None;
        };
        if !state.full_cube()
            // ConcretePowderBlock.getPlacementState: concrete next to water.
            || block.info().name.ends_with("_concrete_powder")
        {
            return None;
        }
        if !crate::sim::predict::border_contains(
            &ghast_physics::BlockView::world_border(&self.world),
            p.pos,
        ) {
            return None;
        }
        let clicked = self.world.block_state(p.pos.x, p.pos.y, p.pos.z)?;
        if !clicked.full_cube() {
            return None;
        }
        // AbstractBlock.onUse of the clicked block, unless sneaking with an item.
        if !(p.sneaking && p.any_item) && activated_full_cube_16(clicked.block().info().name) {
            return None;
        }
        let at = p.face.offset(p.pos);
        if !(0..256).contains(&at.y) {
            return None;
        }
        let there = self.world.block_state(at.x, at.y, at.z)?;
        let name = there.block().info().name;
        if !(there.is_air() || name == "water" || name == "lava") {
            return None;
        }
        // World.canPlace: the player's own box (other entities: the server's updates).
        if holds_player(state, at, &self.player) {
            return None;
        }
        Some((at, state))
    }
}

/// Full-cube blocks whose `onUse` may accept a right click with a block item (from the 1.16.5
/// classes; beehives, pumpkins, TNT, redstone ore and fletching tables pass it on).
fn activated_full_cube_16(name: &str) -> bool {
    const LIST: &[&str] = &[
        "barrel",
        "beacon",
        "blast_furnace",
        "cartography_table",
        "chain_command_block",
        "command_block",
        "crafting_table",
        "dispenser",
        "dropper",
        "furnace",
        "jigsaw",
        "jukebox",
        "loom",
        "note_block",
        "repeating_command_block",
        "respawn_anchor",
        "smithing_table",
        "smoker",
        "structure_block",
    ];
    name.ends_with("shulker_box") || LIST.contains(&name)
}

/// 1.16.5 `Entity.collidesWithStateAtPos`: the state's collision shape at `pos`, for the
/// player's context (scaffolding) and with its model offset (bamboo), overlaps the player's box.
fn holds_player(
    state: ghast_data::v1_16_5::BlockState,
    pos: BlockPos,
    p: &ghast_physics::v1_16_5::PlayerState,
) -> bool {
    let b = &p.bb;
    ghast_physics::v1_16_5::state_collides(
        state,
        [pos.x, pos.y, pos.z],
        [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z],
        &ghast_physics::v1_16_5::CollisionContext::new(p.pos[1], p.input.sneaking),
    )
}

fn sync_pose_16(pose: &mut Pose, p: &ghast_physics::v1_16_5::PlayerState) {
    pose.pos = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
    pose.motion = Vec3::new(p.vel[0], p.vel[1], p.vel[2]);
    pose.yaw = p.yaw;
    pose.pitch = p.pitch;
    pose.on_ground = p.on_ground;
    pose.flying = p.abilities.flying;
    pose.sneaking = p.sneaking();
    pose.sprinting = p.sprinting;
}

#[cfg(all(test, ghast_modern))]
mod tests {
    /// 1.16.5's `VoronoiBiomeAccessType` is the zoom of 26.1's `BiomeManager.getBiome` (whose
    /// port is checked against the 26.1 client): same cells over random seeds and positions.
    #[test]
    fn voronoi_cell_is_the_modern_zoom() {
        let mut r: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r
        };
        for _ in 0..20_000 {
            let seed = next() as i64;
            let p = [next(), next(), next()].map(|v| (v as i32) >> 8);
            assert_eq!(
                super::voronoi_cell(seed, p[0], p[1], p[2]),
                ghast_world::climate::zoom_cell(seed, p[0], p[1], p[2]),
                "seed {seed} at {p:?}"
            );
        }
    }
}

/// A block whose only property is `axis` (x, y, z): logs, wood, stems, hyphae, pillars, basalt,
/// hay, bone blocks (1.16.5 `PillarBlock`, placed along the clicked face's axis).
fn is_pillar_16(block: ghast_data::v1_16_5::Block) -> bool {
    let mut props = block.properties();
    props.len() == 1
        && props.next().is_some_and(|d| {
            d.property == ghast_data::v1_16_5::Property::Axis && d.values.len() == 3
        })
}
