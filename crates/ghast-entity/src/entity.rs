//! Tracked entity state.

use bytes::Bytes;
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
use ghast_protocol::types::slot::v775::ComponentPatch;
use uuid::Uuid;

/// What kind of entity this is, in the id space of the packet that spawned it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EntityType {
    /// A player (`named_entity_spawn`).
    Player,
    /// 1.8 – 1.12 mob id (`spawn_entity_living`; the entity registry id), e.g. 54 = zombie. See
    /// `ghast_data::v1_8::entity(EntityKind::Mob, id)` / `ghast_data::v1_12::entity(..)`.
    LegacyMob(u8),
    /// 1.8 – 1.12 object type (`spawn_entity`), e.g. 2 = item, 1 = boat. See
    /// `ghast_data::v1_8::entity(EntityKind::Object, id)` / `ghast_data::v1_12::entity(..)`.
    LegacyObject(u8),
    /// 1.8 – 1.12 experience orb (`spawn_entity_experience_orb`; orb value in [`Entity::data`]).
    ExperienceOrb,
    /// 1.8 – 1.12 painting (`spawn_entity_painting`).
    Painting,
    /// 1.13+ entity registry id (1.16.5: every spawn packet except players), see
    /// `ghast_data::v1_16_5::entity`.
    Registry(u16),
}

/// Version-independent classification of an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EntityClass {
    /// A player.
    Player,
    /// A dropped item (stack: [`Entity::item`]).
    Item,
    /// An experience orb (value: [`Entity::data`]).
    ExperienceOrb,
    /// A living non-player entity (spawned with the mob-spawn packet).
    Mob,
    /// Any other spawned object (boats, minecarts, arrows, falling blocks, armor stands in 1.8, ...).
    Object,
    /// Paintings.
    Painting,
}

/// An item stack (equipment, item entities, metadata).
///
/// `damage` is the 1.8 damage/metadata value (always 0 in 1.13+, where damage lives in NBT).
/// `nbt` is a private copy of the raw NBT bytes (never a view into a packet buffer).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Item {
    /// Item id.
    pub id: i32,
    /// Stack size.
    pub count: i32,
    /// 1.8 damage / metadata.
    pub damage: i16,
    /// Raw NBT (`None` = no tag).
    pub nbt: Option<Bytes>,
}

impl Item {
    /// A stack (`damage` is 0 where the version has none, `nbt` `None` for no tag).
    #[must_use]
    pub fn new(id: i32, count: i32, damage: i16, nbt: Option<Bytes>) -> Self {
        Item {
            id,
            count,
            damage,
            nbt,
        }
    }
}

/// An active status effect as the server reported it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Effect {
    /// Effect id in the classic 1-based numbering on every version (1 speed, 8 jump boost, 10
    /// regeneration, ...); 26.x: the `minecraft:mob_effect` registry id + 1, the same numbers.
    pub id: i32,
    /// Amplifier (level - 1): 26.x takes 0 to 255; before it, the signed byte of the packet, as
    /// those clients read it (the server's 255 is -1).
    pub amplifier: i16,
    /// Duration in ticks at the time of the packet (not counted down here).
    pub duration: i32,
    /// 1.8: bit 0 = hide particles. 1.12: bit 0 ambient, bit 1 show particles. 1.16: bit 0 ambient,
    /// bit 1 show particles, bit 2 show icon.
    pub flags: u8,
}

/// One entity metadata value (union of the 1.8, 1.12.2 and 1.16.5 serializer types; variants
/// marked 1.16 also occur in 1.12 where 1.12 has that serializer).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum MetaValue {
    /// Byte.
    Byte(i8),
    /// 1.8 short.
    Short(i16),
    /// 1.8 int.
    Int(i32),
    /// 1.16 VarInt.
    VarInt(i32),
    /// Float.
    Float(f32),
    /// String (1.8) / string (1.16).
    String(Box<str>),
    /// 1.16 chat component (raw JSON).
    Chat(Box<str>),
    /// 1.16 optional chat component (raw JSON).
    OptChat(Option<Box<str>>),
    /// Item stack (`None` = empty).
    Item(Option<Item>),
    /// 1.16 boolean.
    Bool(bool),
    /// Rotation (three floats).
    Rotation([f32; 3]),
    /// Block position.
    BlockPos([i32; 3]),
    /// 1.16 optional block position.
    OptBlockPos(Option<[i32; 3]>),
    /// 1.16 direction.
    Direction(i32),
    /// 1.16 optional UUID.
    OptUuid(Option<Uuid>),
    /// 1.16 optional block state (0 = none).
    BlockState(i32),
    /// 1.16 NBT (raw copy).
    Nbt(Bytes),
    /// 1.16 particle (only the particle type id is kept).
    Particle(i32),
    /// 1.16 villager data (type, profession, level).
    VillagerData([i32; 3]),
    /// 1.16 optional VarInt (0 = none, else value + 1).
    OptVarInt(i32),
    /// 1.16 / 26.1 pose.
    Pose(i32),
    /// 26.1 long (VarLong).
    Long(i64),
    /// 26.1 text component (the raw network NBT, copied).
    Component(Bytes),
    /// 26.1 optional text component (raw network NBT).
    OptComponent(Option<Bytes>),
    /// 26.1 item stack (`None` = empty; component patch copied out of the packet).
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    Stack(Option<ghast_protocol::types::slot::v775::ItemStack>),
    /// 26.1 registry or enum value: `(serializer id, value)` (cat / cow / wolf / frog / pig /
    /// chicken / zombie nautilus variants and sound variants, sniffer / armadillo / copper golem
    /// states, humanoid arm).
    Enum(u8, i32),
    /// 26.1 vector (three floats).
    Vector3([f32; 3]),
    /// 26.1 quaternion (four floats).
    Quaternion([f32; 4]),
    /// 26.1 value kept as its raw wire bytes, copied: `(serializer id, bytes)` (optional block
    /// state, particle, particle list, optional global position, painting variant, resolvable
    /// profile).
    Raw(u8, Bytes),
}

/// The metadata of one entity: `(index, value)` pairs, at most one per index, in arrival order.
///
/// Scalar updates overwrite in place (no allocation). The pairs live in one exact-size heap
/// block (no spare capacity): an entity typically has a handful of entries, set once at spawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    entries: Box<[(u8, MetaValue)]>,
}

impl Metadata {
    /// The value at `index`.
    #[must_use]
    pub fn get(&self, index: u8) -> Option<&MetaValue> {
        self.entries
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, v)| v)
    }

    /// Sets the value at `index`.
    pub fn set(&mut self, index: u8, value: MetaValue) {
        match self.entries.iter_mut().find(|(i, _)| *i == index) {
            Some(slot) => slot.1 = value,
            None => self.push_new(index, value),
        }
    }

    /// Forgets the value at `index`.
    #[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
    pub(crate) fn remove(&mut self, index: u8) {
        let mut v = std::mem::take(&mut self.entries).into_vec();
        v.retain(|(i, _)| *i != index);
        self.entries = v.into_boxed_slice();
    }

    /// Appends a new index (the block grows by exactly one entry).
    #[cold]
    #[inline(never)]
    fn push_new(&mut self, index: u8, value: MetaValue) {
        let mut v = Vec::with_capacity(self.entries.len() + 1);
        v.extend(std::mem::take(&mut self.entries));
        v.push((index, value));
        self.entries = v.into_boxed_slice();
    }

    /// Applies `src` (drained) in order, as [`Metadata::set`] would one by one, skipping indices
    /// `keep` refuses; grows the block at most once, to the exact size.
    #[inline]
    pub(crate) fn set_from(&mut self, src: &mut Vec<(u8, MetaValue)>, keep: impl Fn(u8) -> bool) {
        let mut it = src.drain(..);
        // Overwrites in place until the first index this entity does not have yet.
        while let Some((i, v)) = it.next() {
            if !keep(i) {
                continue;
            }
            match self.entries.iter_mut().find(|(k, _)| *k == i) {
                Some(slot) => slot.1 = v,
                None => return self.grow_from((i, v), it, keep),
            }
        }
    }

    /// The rest of [`Metadata::set_from`] once a new index occurs: one exact-size block.
    #[cold]
    #[inline(never)]
    fn grow_from(
        &mut self,
        first: (u8, MetaValue),
        rest: std::vec::Drain<'_, (u8, MetaValue)>,
        keep: impl Fn(u8) -> bool,
    ) {
        let tail = rest.as_slice();
        let mut new = 1;
        for (j, (i, _)) in tail.iter().enumerate() {
            if keep(*i)
                && *i != first.0
                && !self.entries.iter().any(|(k, _)| k == i)
                && !tail[..j].iter().any(|(k, _)| k == i)
            {
                new += 1;
            }
        }
        let mut out = Vec::with_capacity(self.entries.len() + new);
        out.extend(std::mem::take(&mut self.entries));
        out.push(first);
        for (i, v) in rest {
            if !keep(i) {
                continue;
            }
            match out.iter_mut().find(|(k, _)| *k == i) {
                Some(slot) => slot.1 = v,
                None => out.push((i, v)),
            }
        }
        debug_assert_eq!(out.len(), out.capacity());
        self.entries = out.into_boxed_slice();
    }

    /// All entries.
    pub fn iter(&self) -> impl Iterator<Item = (u8, &MetaValue)> {
        self.entries.iter().map(|(i, v)| (*i, v))
    }

    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` when nothing has been received.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Byte at `index` (`Byte` values only).
    #[must_use]
    pub fn byte(&self, index: u8) -> Option<i8> {
        match self.get(index)? {
            MetaValue::Byte(b) => Some(*b),
            _ => None,
        }
    }

    /// Float at `index`.
    #[must_use]
    pub fn float(&self, index: u8) -> Option<f32> {
        match self.get(index)? {
            MetaValue::Float(f) => Some(*f),
            _ => None,
        }
    }

    /// Item at `index` (`Some(None)` = an empty stack was sent).
    #[must_use]
    pub fn item(&self, index: u8) -> Option<Option<&Item>> {
        match self.get(index)? {
            MetaValue::Item(i) => Some(i.as_ref()),
            _ => None,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries = Box::default();
    }

    pub(crate) fn entries_mut(&mut self) -> impl Iterator<Item = &mut (u8, MetaValue)> {
        self.entries.iter_mut()
    }

    /// Heap bytes held (for the size tests).
    #[cfg(test)]
    pub(crate) fn heap_bytes(&self) -> usize {
        std::mem::size_of_val::<[(u8, MetaValue)]>(&self.entries)
    }
}

/// The rarely set parts of an entity (passengers, leash, effects), behind one pointer: most
/// entities never have any of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Links {
    /// 26.x players: the profile name the entity was created with, once its tab-list entry is
    /// gone (vanilla's player keeps its `GameProfile`).
    pub(crate) profile_name: Option<Box<str>>,
    pub(crate) leash_holder: Option<i32>,
    pub(crate) passengers: Vec<i32>,
    pub(crate) effects: Vec<Effect>,
    /// 1.16.5 leash knot moved by a position packet: the block it spawned on, whose box the
    /// client keeps (only the knot's constructor builds one).
    pub(crate) knot_block: Option<[i32; 3]>,
    /// The maximum health the server sent and its base value without the modifiers
    /// ([`crate::Config::max_health`]; not kept while both are 20).
    pub(crate) max_health: Option<[f32; 2]>,
    /// 26.x with [`crate::Config::item_data`]: the components of the worn items that have some, by
    /// slot.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) gear: Vec<(u8, ComponentPatch)>,
}

/// The protocol family an entity was tracked with (selects metadata indices and size rules).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Era {
    /// 1.8.x.
    #[default]
    V1_8,
    /// 1.9 – 1.12 (implemented: 1.12.2).
    V1_12,
    /// 1.16.5.
    V1_16,
    /// 26.1.
    V26,
    /// 26.2 (the same modern state as 26.1, with 26.2's ids and sizes).
    V26_2,
    /// 26.3 (the same modern state, with 26.3's ids, sizes and movement model).
    V26_3,
    /// 26.4 (the same modern state, with 26.4's ids, sizes and movement model).
    V26_4,
}

/// 1.16 registry ids used by [`Entity::class`].
const ITEM_1_16: u16 = 37;
const XP_ORB_1_16: u16 = 24;
const PAINTING_1_16: u16 = 55;
/// 1.16 registry id of the item frame (for [`Entity::framed_map`]).
const ITEM_FRAME_1_16: u16 = 38;
/// `filled_map` item ids: 1.8 / 1.12 and 1.16.5.
const FILLED_MAP_LEGACY: i32 = 358;
const FILLED_MAP_1_16: i32 = 733;

/// A 1.8 – 1.16.5 item frame's facing (`hanging` exists only with a legacy version).
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
fn legacy_frame_facing(e: &Entity) -> Option<u8> {
    crate::hanging::frame_facing(e)
}

#[cfg(not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")))]
fn legacy_frame_facing(_: &Entity) -> Option<u8> {
    None
}

/// 1.16.5 `FilledMapItem.getMapId` on a stack's raw NBT: the `map` entry when it is a number
/// (`contains("map", 99)`, then `getInt`), else 0; unreadable NBT counts as no tag.
fn nbt_map_tag(nbt: &Bytes) -> i32 {
    use ghast_protocol::nbt::{RawNbt, Tag};
    let Ok(Some(t)) = RawNbt::from_bytes(nbt.clone()).and_then(|r| r.parse()) else {
        return 0;
    };
    let Some(c) = t.tag.as_compound() else {
        return 0;
    };
    // A Java `HashMap` keeps the last duplicate.
    match c.0.iter().rev().find(|(k, _)| k == "map").map(|(_, v)| v) {
        Some(Tag::Byte(v)) => i32::from(*v),
        Some(Tag::Short(v)) => i32::from(*v),
        Some(Tag::Int(v)) => *v,
        Some(Tag::Long(v)) => *v as i32,
        Some(Tag::Float(v)) => v.floor() as i32,
        Some(Tag::Double(v)) => v.floor() as i32,
        _ => 0,
    }
}

/// What an entity wears or holds where, the same on every version ([`Entity::equipment_in`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EquipmentSlot {
    /// The held item.
    MainHand,
    /// The other hand (1.9+).
    OffHand,
    /// Boots.
    Feet,
    /// Leggings.
    Legs,
    /// Chestplate or elytra.
    Chest,
    /// Helmet, or whatever is on the head.
    Head,
    /// Horse armor, a wolf's armor, a llama's carpet, a happy ghast's harness (26.x).
    Body,
    /// A saddle (26.x).
    Saddle,
}

impl EquipmentSlot {
    /// Every slot, in the order of 26.x's slot numbers.
    pub const ALL: &'static [EquipmentSlot] = &[
        Self::MainHand,
        Self::OffHand,
        Self::Feet,
        Self::Legs,
        Self::Chest,
        Self::Head,
        Self::Body,
        Self::Saddle,
    ];
}

/// Number of equipment slots kept (1.16: main hand, off hand, feet, legs, chest, head;
/// 26.x: also body (6) and saddle (7); 1.8: held, boots, leggings, chestplate, helmet in slots
/// 0..=4).
pub const EQUIPMENT_SLOTS: usize = 8;
const _: () = assert!(EquipmentSlot::ALL.len() == EQUIPMENT_SLOTS);

/// A tracked entity, as the vanilla client knows it from the server's packets.
#[derive(Clone, Debug)]
pub struct Entity {
    pub(crate) id: i32,
    pub(crate) uuid: Uuid,
    pub(crate) ty: EntityType,
    pub(crate) living: bool,
    /// The tracker's protocol family.
    pub(crate) era: Era,
    /// Vanilla size table entry (resolved at spawn).
    pub(crate) sizer: Option<&'static ghast_data::VanillaEntitySize>,
    pub(crate) pos: [f64; 3],
    /// Per version: 1.8 the server position in 1/32 blocks (`serverPos`, i32 values); 1.9 – 1.12
    /// the tracked position in 1/4096 blocks (`lfloor(x * 4096)`, plus moves); 26.1 the
    /// `VecDeltaCodec` base (`f64` bits).
    pub(crate) traced: [i64; 3],
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
    pub(crate) head_yaw: f32,
    pub(crate) velocity: [f64; 3],
    pub(crate) on_ground: bool,
    pub(crate) data: i32,
    pub(crate) meta: Metadata,
    pub(crate) equipment: Option<Box<[Option<Item>; EQUIPMENT_SLOTS]>>,
    /// The vehicle's id (valid with `rides`; an `Option<i32>` would take 8 bytes here).
    pub(crate) vehicle_id: i32,
    /// [`Entity::RIDES`] (`vehicle_id` is valid), [`Entity::DEAD`] (a living entity's death
    /// event: `LivingEntity.handleEntityEvent(3)` sets its health to 0), [`Entity::SIMULATED`]
    /// (1.16: `pos` is the client's own copy, `traced` the tracked position's bits).
    pub(crate) bits: u8,
    /// Passengers, leash and effects (`None` = none of them).
    pub(crate) links: Option<Box<Links>>,
    /// The client view's drawn state and clocks (`None` without `track_client_motion`, and for
    /// entities it does not keep).
    pub(crate) client: Option<Box<crate::drawn::Client>>,
    /// 26.1 client state (codec base, interpolation, size keys), boxed: one pointer for the
    /// other versions.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) m: crate::modern_state::Ext,
}

impl Entity {
    pub(crate) fn new(id: i32, ty: EntityType) -> Self {
        Entity {
            id,
            uuid: Uuid::nil(),
            ty,
            living: matches!(ty, EntityType::Player | EntityType::LegacyMob(_)),
            era: Era::V1_8,
            sizer: None,
            pos: [0.0; 3],
            traced: [0; 3],
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
            velocity: [0.0; 3],
            on_ground: false,
            data: 0,
            meta: Metadata::default(),
            equipment: None,
            links: None,
            client: None,
            vehicle_id: 0,
            bits: 0,
            #[cfg(any(
                feature = "v26_1",
                feature = "v26_2",
                feature = "v26_3",
                feature = "v26_4"
            ))]
            m: crate::modern_state::Ext::default(),
        }
    }

    pub(crate) const RIDES: u8 = 1;
    /// A living entity died (set only without metadata tracking, and only before 26.x).
    pub(crate) const DEAD: u8 = 2;
    /// The client ran the entity's own tick (1.16 tracker's `client_simulated`): `pos` is the
    /// client's position, the tracked (packet) position is kept in `traced` as `f64` bits.
    #[cfg_attr(not(feature = "v1_16_5"), allow(dead_code))]
    pub(crate) const SIMULATED: u8 = 4;
    /// 1.8 ageable mobs: the scale the client applied in the entity's last tick is the baby's
    /// (`PassiveEntity.tickMovement` sets it from the age then, see `v1_8::age_changed`).
    #[cfg_attr(not(feature = "v1_8"), allow(dead_code))]
    pub(crate) const BABY_SIZE: u8 = 8;

    /// Whether it rides a vehicle.
    #[inline]
    pub(crate) fn rides(&self) -> bool {
        self.bits & Self::RIDES != 0
    }

    /// A living entity's death event arrived and no metadata is kept to say so (before 26.x;
    /// [`Entity::is_alive`]).
    #[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
    #[inline]
    pub(crate) fn mark_dead(&mut self) {
        if self.living {
            self.bits |= Self::DEAD;
        }
    }

    /// The bot respawned (before 26.x): its new player lives. The dead one's health (metadata
    /// `health`) is dropped, also where the client copies the metadata over; the server sends
    /// the new health.
    #[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
    pub(crate) fn revive(&mut self, health: u8) {
        self.bits &= !Self::DEAD;
        if !self.is_alive() {
            self.meta.remove(health);
        }
    }

    /// The links, allocated on first use.
    #[inline]
    pub(crate) fn links_mut(&mut self) -> &mut Links {
        self.links.get_or_insert_with(Box::default)
    }

    /// Sets the vehicle (dismounting allocates nothing).
    #[inline]
    pub(crate) fn set_vehicle(&mut self, v: Option<i32>) {
        if v.is_some() {
            self.bits |= Self::RIDES;
        } else {
            self.bits &= !Self::RIDES;
        }
        self.vehicle_id = v.unwrap_or(0);
    }

    /// Takes the vehicle.
    #[inline]
    pub(crate) fn take_vehicle(&mut self) -> Option<i32> {
        let v = self.vehicle();
        self.set_vehicle(None);
        v
    }

    /// Sets the leash holder.
    #[inline]
    pub(crate) fn set_leash_holder(&mut self, h: Option<i32>) {
        match (&mut self.links, h) {
            (Some(l), h) => l.leash_holder = h,
            (None, None) => {}
            (None, Some(_)) => self.links_mut().leash_holder = h,
        }
        self.tidy_links();
    }

    /// Takes the passenger list (no allocation when there is none).
    #[inline]
    pub(crate) fn take_passengers(&mut self) -> Vec<i32> {
        let p = self
            .links
            .as_mut()
            .map(|l| std::mem::take(&mut l.passengers))
            .unwrap_or_default();
        self.tidy_links();
        p
    }

    /// Removes `id` from the passengers.
    #[inline]
    pub(crate) fn remove_passenger(&mut self, id: i32) {
        if let Some(l) = &mut self.links {
            l.passengers.retain(|&p| p != id);
        }
        self.tidy_links();
    }

    /// Replaces the passenger list.
    #[inline]
    pub(crate) fn set_passengers(&mut self, p: Vec<i32>) {
        if !p.is_empty() || self.links.is_some() {
            self.links_mut().passengers = p;
        }
        self.tidy_links();
    }

    /// Adds a passenger.
    #[inline]
    pub(crate) fn push_passenger(&mut self, id: i32) {
        self.links_mut().passengers.push(id);
    }

    /// Clears the effects.
    #[inline]
    pub(crate) fn clear_effects(&mut self) {
        if let Some(l) = &mut self.links {
            l.effects = Vec::new();
        }
        self.tidy_links();
    }

    /// A respawn that does not keep our player's attributes: the maximum health is the default
    /// again, or the base value the server sent (`keep_base`, 26.x `assignBaseValues`).
    pub(crate) fn respawn_max_health(&mut self, keep_base: bool) {
        if let Some(l) = &mut self.links {
            l.max_health = (l.max_health)
                .filter(|&[_, base]| keep_base && base != 20.0)
                .map(|[_, base]| [base, base]);
        }
        self.tidy_links();
    }

    /// Frees the links once they are all empty.
    #[inline]
    pub(crate) fn tidy_links(&mut self) {
        if self.links.as_ref().is_some_and(|l| {
            #[cfg(any(
                feature = "v26_1",
                feature = "v26_2",
                feature = "v26_3",
                feature = "v26_4"
            ))]
            if !l.gear.is_empty() {
                return false;
            }
            l.leash_holder.is_none()
                && l.profile_name.is_none()
                && l.passengers.is_empty()
                && l.effects.is_empty()
                && l.knot_block.is_none()
                && l.max_health.is_none()
        }) {
            self.links = None;
        }
    }

    /// Heap bytes this entity holds (metadata block, equipment, links with their buffers, the
    /// modern state; for the size tests).
    #[cfg(test)]
    pub(crate) fn heap_bytes(&self) -> usize {
        let mut n = self.meta.heap_bytes();
        if self.equipment.is_some() {
            n += std::mem::size_of::<[Option<Item>; EQUIPMENT_SLOTS]>();
        }
        if let Some(l) = &self.links {
            n += std::mem::size_of::<Links>()
                + l.passengers.capacity() * 4
                + l.effects.capacity() * std::mem::size_of::<Effect>();
        }
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if self.m.0.is_some() {
            n += std::mem::size_of::<crate::modern_state::State>();
        }
        if self.client.is_some() {
            n += std::mem::size_of::<crate::drawn::Client>();
        }
        n
    }

    /// Network entity id.
    #[must_use]
    pub fn id(&self) -> i32 {
        self.id
    }

    /// UUID (nil for 1.8 entities other than players).
    #[must_use]
    pub fn uuid(&self) -> Uuid {
        self.uuid
    }

    /// Type.
    #[must_use]
    pub fn entity_type(&self) -> EntityType {
        self.ty
    }

    /// Vanilla `isAlive` as far as the packets tell: `false` for a living entity once it died
    /// (its death event, which sets the health to 0 like `LivingEntity.handleEntityEvent(3)`, with
    /// or without [`crate::Config::metadata`]; or the server's health is not above 0) — it stays
    /// tracked during the death animation (about 20 ticks) until the server removes it, and
    /// the vanilla client can still pick and hit it then (the hit does no damage). `true` for
    /// other entities.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        if !self.living {
            return true;
        }
        if self.bits & Self::DEAD != 0 {
            return false;
        }
        let health: Option<f32> = match self.era {
            #[cfg(feature = "v26_1")]
            Era::V26 => return crate::v26_1::alive(self),
            #[cfg(feature = "v26_2")]
            Era::V26_2 => return crate::v26_2::alive(self),
            #[cfg(feature = "v26_3")]
            Era::V26_3 => return crate::v26_3::alive(self),
            #[cfg(feature = "v26_4")]
            Era::V26_4 => return crate::v26_4::alive(self),
            #[cfg(feature = "v1_8")]
            Era::V1_8 => crate::v1_8::health(self),
            #[cfg(feature = "v1_12")]
            Era::V1_12 => crate::v1_12::health(self),
            #[cfg(feature = "v1_16_5")]
            Era::V1_16 => crate::v1_16_5::health(self),
            // A tracker only stamps eras of versions compiled in.
            #[allow(unreachable_patterns)]
            _ => None,
        };
        // getHealth() > 0 (NaN is not alive)
        health.is_none_or(|h| h > 0.0)
    }

    /// Whether the entity is a baby (an ageable mob, a zombie, ... in its baby form), on every
    /// version. 26.x keeps the flag with and without [`crate::Config::metadata`]; the older
    /// versions read it from the metadata store (without it: `false`). `false` for types that
    /// have no baby form.
    #[must_use]
    pub fn is_baby(&self) -> bool {
        match self.era {
            #[cfg(feature = "v26_1")]
            Era::V26 => crate::v26_1::is_baby(self),
            #[cfg(feature = "v26_2")]
            Era::V26_2 => crate::v26_2::is_baby(self),
            #[cfg(feature = "v26_3")]
            Era::V26_3 => crate::v26_3::is_baby(self),
            #[cfg(feature = "v26_4")]
            Era::V26_4 => crate::v26_4::is_baby(self),
            #[cfg(feature = "v1_8")]
            Era::V1_8 => crate::v1_8::is_baby(self),
            #[cfg(feature = "v1_12")]
            Era::V1_12 => crate::v1_12::is_baby(self),
            #[cfg(feature = "v1_16_5")]
            Era::V1_16 => crate::v1_16_5::is_baby(self),
            #[allow(unreachable_patterns)]
            _ => false,
        }
    }

    /// The custom name as plain text, on every version (with [`crate::Config::metadata`]):
    /// 1.8 / 1.12 the string as sent (legacy `§` formatting codes kept), 1.16.5 the chat JSON's
    /// text, 26.x the text component's text (`ghast_protocol::chat`). `None` without a name.
    #[must_use]
    pub fn custom_name_text(&self) -> Option<String> {
        match self.era {
            #[cfg(feature = "v26_1")]
            Era::V26 => crate::v26_1::custom_name_text(self),
            #[cfg(feature = "v26_2")]
            Era::V26_2 => crate::v26_2::custom_name_text(self),
            #[cfg(feature = "v26_3")]
            Era::V26_3 => crate::v26_3::custom_name_text(self),
            #[cfg(feature = "v26_4")]
            Era::V26_4 => crate::v26_4::custom_name_text(self),
            #[cfg(feature = "v1_8")]
            Era::V1_8 => crate::v1_8::custom_name(self).map(str::to_owned),
            #[cfg(feature = "v1_12")]
            Era::V1_12 => crate::v1_12::custom_name(self).map(str::to_owned),
            #[cfg(feature = "v1_16_5")]
            Era::V1_16 => {
                crate::v1_16_5::custom_name(self).map(ghast_protocol::chat::to_plain_text)
            }
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    /// Version-independent class.
    #[must_use]
    pub fn class(&self) -> EntityClass {
        #[cfg(feature = "v26_1")]
        if self.era == Era::V26 {
            return crate::v26_1::class(self);
        }
        #[cfg(feature = "v26_2")]
        if self.era == Era::V26_2 {
            return crate::v26_2::class(self);
        }
        #[cfg(feature = "v26_3")]
        if self.era == Era::V26_3 {
            return crate::v26_3::class(self);
        }
        #[cfg(feature = "v26_4")]
        if self.era == Era::V26_4 {
            return crate::v26_4::class(self);
        }
        match self.ty {
            EntityType::Player => EntityClass::Player,
            EntityType::LegacyObject(2) | EntityType::Registry(ITEM_1_16) => EntityClass::Item,
            EntityType::ExperienceOrb | EntityType::Registry(XP_ORB_1_16) => {
                EntityClass::ExperienceOrb
            }
            EntityType::Painting | EntityType::Registry(PAINTING_1_16) => EntityClass::Painting,
            _ if self.living => EntityClass::Mob,
            _ => EntityClass::Object,
        }
    }

    /// The stack of an item entity (`None` before the server sent it; kept without
    /// [`Config::metadata`](crate::Config) too). Always `None` on 26.1, whose stacks carry data
    /// components: see `v26_1::item_stack` / `v26_1::item_count`.
    #[must_use]
    pub fn item(&self) -> Option<&Item> {
        if matches!(self.era, Era::V26 | Era::V26_2 | Era::V26_3 | Era::V26_4) {
            return None;
        }
        let index = match self.ty {
            EntityType::LegacyObject(2) if self.era == Era::V1_12 => 6,
            EntityType::LegacyObject(2) => 10,
            EntityType::Registry(ITEM_1_16) => 7,
            _ => return None,
        };
        self.meta.item(index).flatten()
    }

    /// The id of the map an item frame shows (glow item frames included): the id a held map of
    /// the same stack has (`ghast_inventory::Stack::map_id`) and the key of the map's pixels the
    /// client keeps. `None` for other entities, an empty frame, a framed item that is not a
    /// filled map, and before the frame's item arrived.
    ///
    /// - 1.8.9 / 1.12.2: a framed `filled_map` (item 358): its damage value
    ///   (`FilledMapItem`: `"map_" + getData()`). Needs [`Config::metadata`](crate::Config).
    /// - 1.16.5: a framed `filled_map`: its `map` tag, 0 without one
    ///   (`FilledMapItem.getMapId`). The frame's stack is kept without the metadata switch too.
    /// - 26.x: the stack's `minecraft:map_id` component, whatever the item
    ///   (`ItemFrame.getFramedMapId`). Kept with and without
    ///   [`Config::metadata`](crate::Config): the tracker reads it in the decode step that picks
    ///   the frame's 1 x 1 box.
    #[must_use]
    pub fn framed_map(&self) -> Option<i32> {
        let (index, filled_map) = match (self.era, self.ty) {
            (Era::V1_8, EntityType::LegacyObject(71)) => (8, FILLED_MAP_LEGACY),
            (Era::V1_12, EntityType::LegacyObject(71)) => (6, FILLED_MAP_LEGACY),
            (Era::V1_16, EntityType::Registry(ITEM_FRAME_1_16)) => (7, FILLED_MAP_1_16),
            #[cfg(any(
                feature = "v26_1",
                feature = "v26_2",
                feature = "v26_3",
                feature = "v26_4"
            ))]
            (Era::V26 | Era::V26_2 | Era::V26_3 | Era::V26_4, _) => {
                return crate::modern_boxes::framed_map(self);
            }
            _ => return None,
        };
        let item = self.meta.item(index).flatten()?;
        if item.id != filled_map {
            return None;
        }
        if self.era != Era::V1_16 {
            return Some(i32::from(item.damage));
        }
        Some(item.nbt.as_ref().map_or(0, nbt_map_tag))
    }

    /// The direction an item frame faces (away from the block it hangs on), as the 3-D
    /// direction id: 0 down, 1 up, 2 north, 3 south, 4 west, 5 east (the order of the dig /
    /// place packets' faces). 1.8.9 / 1.12.2 frames only face the four horizontal ways.
    /// `None` for other entities. The block the frame occupies is the one containing its
    /// [`Entity::position`] (the box centre, 1/32 block in front of the wall).
    #[must_use]
    pub fn frame_facing(&self) -> Option<u8> {
        match self.era {
            #[cfg(any(
                feature = "v26_1",
                feature = "v26_2",
                feature = "v26_3",
                feature = "v26_4"
            ))]
            Era::V26 | Era::V26_2 | Era::V26_3 | Era::V26_4 => {
                crate::modern_boxes::frame_facing(self)
            }
            _ => legacy_frame_facing(self),
        }
    }

    /// An item frame's rotation as the server set it (`ItemFrame.getRotation`, 0 – 7 from a
    /// vanilla server: eighth turns of a framed item; a framed map is drawn turned by
    /// `rotation % 4` quarter turns on every version). `None` for other entities and before the
    /// server sent one. Needs [`Config::metadata`](crate::Config) on every version.
    #[must_use]
    pub fn frame_rotation(&self) -> Option<i32> {
        let index = match (self.era, self.ty) {
            (Era::V1_8, EntityType::LegacyObject(71)) => {
                return self.meta.byte(9).map(i32::from);
            }
            (Era::V1_12, EntityType::LegacyObject(71)) => 7,
            (Era::V1_16, EntityType::Registry(ITEM_FRAME_1_16)) => 8,
            #[cfg(any(
                feature = "v26_1",
                feature = "v26_2",
                feature = "v26_3",
                feature = "v26_4"
            ))]
            (Era::V26 | Era::V26_2 | Era::V26_3 | Era::V26_4, _)
                if crate::modern_boxes::kind(self.m.td)
                    == Some(crate::modern_boxes::Kind::Frame) =>
            {
                10
            }
            _ => return None,
        };
        match self.meta.get(index)? {
            MetaValue::VarInt(r) => Some(*r),
            _ => None,
        }
    }

    /// Vanilla client-side dimensions: the type's size from ghast-data (checked against the
    /// oracle), with the variant the client applies from metadata (baby, slime size, wither
    /// skeleton, elder guardian, small / marker armor stand, 1.16 player pose). `None` for
    /// hanging entities (paintings, item frames, leash knots), whose box comes from facing.
    ///
    /// Variants vanilla applies on the entity's next client tick are applied immediately (except
    /// a 1.8 ageable mob's age with the client view on: its scale follows in the next client
    /// tick), and the old-min-corner quirk after a resize is not modelled.
    #[must_use]
    pub fn dimensions(&self) -> Option<ghast_data::EntityDimensions> {
        let vs = self.sizer?;
        match self.era {
            #[cfg(feature = "v1_8")]
            Era::V1_8 => crate::v1_8::dimensions(self, vs),
            #[cfg(feature = "v1_12")]
            Era::V1_12 => crate::v1_12::dimensions(self, vs),
            #[cfg(feature = "v1_16_5")]
            Era::V1_16 => crate::v1_16_5::dimensions(self, vs),
            #[cfg(feature = "v26_1")]
            Era::V26 => {
                let _ = vs;
                crate::v26_1::dimensions(self)
            }
            #[cfg(feature = "v26_2")]
            Era::V26_2 => {
                let _ = vs;
                crate::v26_2::dimensions(self)
            }
            #[cfg(feature = "v26_3")]
            Era::V26_3 => {
                let _ = vs;
                crate::v26_3::dimensions(self)
            }
            #[cfg(feature = "v26_4")]
            Era::V26_4 => {
                let _ = vs;
                crate::v26_4::dimensions(self)
            }
            // A tracker only stamps eras of versions compiled in.
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }

    /// How much the crosshair pick grows this entity's box (vanilla `getCollisionBorderSize` /
    /// `getTargetingMargin`, from the type's size table: 0.1 for most 1.8 types, 0 since 1.9,
    /// 1.0 for fireballs); 0 when the type has no size entry.
    #[must_use]
    pub fn targeting_margin(&self) -> f32 {
        #[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
        if self.sizer.is_none()
            && let Some(m) = crate::hanging::margin(self)
        {
            return m;
        }
        self.sizer.map_or(0.0, |s| s.targeting_margin)
    }

    /// `(width, height)` of [`Entity::dimensions`].
    #[must_use]
    pub fn size(&self) -> Option<(f32, f32)> {
        self.dimensions().map(|d| (d.width, d.height))
    }

    /// Vanilla bounding box at the server position, `[min_x, min_y, min_z, max_x, max_y,
    /// max_z]` (bit-exact `EntityDimensions::bounding_box`).
    #[must_use]
    pub fn bounding_box(&self) -> Option<[f64; 6]> {
        let [x, y, z] = self.pos;
        let Some(d) = self.dimensions() else {
            return self.hanging_box(self.pos);
        };
        let b = d.bounding_box(x, y, z);
        Some([b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z])
    }

    /// 26.x: `true` when the centred dimensions box ([`Entity::bounding_box`]) lies wholly
    /// outside `lo` – `hi` (touching is not outside), the same sums compared axis by axis, so a
    /// scan drops a far entity after one or two of them. `false` for an entity without such a
    /// box: test [`Entity::bounding_box`] then. Not part of the API.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    #[doc(hidden)]
    #[must_use]
    #[inline]
    pub fn plain_box_misses(&self, lo: &[f64; 3], hi: &[f64; 3]) -> bool {
        let [x, y, z] = self.pos;
        let Some(d) = self.m.dims().filter(|_| self.sizer.is_some()) else {
            return false;
        };
        let half = f64::from(d.width / 2.0);
        x + half < lo[0]
            || x - half > hi[0]
            || z + half < lo[2]
            || z - half > hi[2]
            || y + f64::from(d.height) < lo[1]
            || y > hi[1]
    }

    /// `true` for players.
    #[must_use]
    pub fn is_player(&self) -> bool {
        self.ty == EntityType::Player
    }

    /// The **server position**: exactly the coordinates the vanilla client tracks from the
    /// packets (1.8: `serverPos / 32.0`; 1.12: spawn / teleport coordinates, after a relative
    /// move the tracked 1/4096 position; 1.16: the packet coordinates, rel moves applied in
    /// 1/4096 fixed point). The vanilla client draws and picks the entity at a position that
    /// interpolates towards this over 3 ticks: [`Entity::drawn_position`].
    ///
    /// **26.1** is different: this is the entity's *current* position as the client holds it
    /// (`Entity.position()`): position packets of interpolated entities (living entities, boats,
    /// minecarts) set a target the entity reaches over 3 calls of `v26_1::Tracker::tick`, others
    /// move at once. That is the position vanilla's crosshair pick reads at tick time (with
    /// [`Entity::bounding_box`]); the packet coordinates are `v26_1::server_position`.
    #[must_use]
    pub fn position(&self) -> [f64; 3] {
        self.pos
    }

    /// The position the vanilla client draws this entity at and its crosshair pick reads: the
    /// server position ([`Entity::position`]) followed over the client's interpolation steps.
    ///
    /// - **1.8.9 / 1.12.2** players, mobs and armor stands: a position packet sets a target that
    ///   the entity reaches over 3 client ticks (1/3, 1/2, then the rest of the remaining way;
    ///   every move, look or bare `entity` packet restarts the 3 steps), as
    ///   `LivingEntity.tickMovement` / `OtherClientPlayerEntity.tickMovement` move it.
    /// - **1.16.5** living entities, boats and shulkers: the 1.16 client view's position.
    /// - **26.x**: [`Entity::position`] (the 26.x tracker already holds the client's position).
    ///
    /// Needs the tracker's `track_client_motion` (the ghast client turns it on with entity
    /// tracking) and its `tick_client` once per client tick; otherwise, and for the entities the
    /// view does not interpolate, this is [`Entity::position`].
    #[must_use]
    #[inline]
    pub fn drawn_position(&self) -> [f64; 3] {
        match &self.client {
            Some(c) if c.lerp != crate::drawn::Lerp::External || c.bb.is_some() => c.pos,
            _ => self.pos,
        }
    }

    /// 1.8.9 / 1.12.2 client view: `onGround` of the client's copy — the last position packet's
    /// flag ([`Entity::on_ground`]) unless a moving piston moved the copy since (its move sets
    /// it). Without the client view: [`Entity::on_ground`].
    #[must_use]
    #[inline]
    pub fn drawn_on_ground(&self) -> bool {
        self.client
            .as_deref()
            .and_then(|c| c.ground)
            .unwrap_or(self.on_ground)
    }

    /// 1.8.9 / 1.12.2 client view: `inWeb` of the client's copy (a moving piston's push into a
    /// cobweb sets it, its next push uses and clears it). `false` without the client view.
    #[must_use]
    #[inline]
    pub fn drawn_in_web(&self) -> bool {
        self.client.as_deref().is_some_and(|c| c.in_web)
    }

    /// The bounding box at [`Entity::drawn_position`] (1.16.5: the client view's box, which
    /// keeps its minimum corner after a growing resize until the next move), `[min_x, min_y,
    /// min_z, max_x, max_y, max_z]`. This is the box vanilla's crosshair pick tests.
    #[must_use]
    #[inline]
    pub fn drawn_bounding_box(&self) -> Option<[f64; 6]> {
        let [x, y, z] = match self.client.as_deref() {
            None => self.pos,
            Some(c) if c.bb.is_some() => return c.bb,
            Some(c) if c.lerp != crate::drawn::Lerp::External => c.pos,
            Some(_) => self.pos,
        };
        let Some(d) = self.dimensions() else {
            return self.hanging_box([x, y, z]);
        };
        let b = d.bounding_box(x, y, z);
        Some([b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z])
    }

    /// The box of an entity without a centred dimensions box: 1.8 – 1.16 hanging entities
    /// (paintings, item frames, leash knots: from the facing); 26.x also shulkers, interaction
    /// entities and wind charges (`crate::modern_boxes`, at the entity's own position).
    #[inline]
    fn hanging_box(&self, p: [f64; 3]) -> Option<[f64; 6]> {
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if let Some(k) = crate::modern_boxes::kind(self.m.td) {
            return crate::modern_boxes::bounding_box(self, k);
        }
        #[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
        {
            crate::hanging::hanging_box(self, p)
        }
        #[cfg(not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")))]
        {
            let _ = p;
            None
        }
    }

    /// 1.8.9 / 1.12.2 client view: where vanilla's entity searches (`World.getEntitiesIn`, the
    /// crosshair pick) meet this entity, as a sort key — chunk x, chunk z, section, then the
    /// order in which the section's list took it (entities move between lists at their tick).
    /// Entities overlapping on the pick ray are chosen by this order. `None` without the view.
    #[must_use]
    pub fn search_order(&self) -> Option<(i32, i32, i32, u32)> {
        match &self.client {
            Some(c) if c.lerp != crate::drawn::Lerp::External => Some(c.order()),
            _ => None,
        }
    }

    /// The drawn `(yaw, pitch)` (1.8.9 / 1.12.2 interpolated like [`Entity::drawn_position`];
    /// otherwise [`Entity::yaw`] / [`Entity::pitch`]).
    #[must_use]
    pub fn drawn_rotation(&self) -> (f32, f32) {
        match &self.client {
            Some(c)
                if matches!(
                    c.lerp,
                    crate::drawn::Lerp::Player
                        | crate::drawn::Lerp::Living
                        | crate::drawn::Lerp::Boat
                        | crate::drawn::Lerp::Minecart
                        | crate::drawn::Lerp::Boat12
                        | crate::drawn::Lerp::Shulker
                ) || (c.lerp == crate::drawn::Lerp::External && c.bb.is_some()) =>
            {
                (c.rot[0], c.rot[1])
            }
            _ => (self.yaw, self.pitch),
        }
    }

    /// 1.8.9 / 1.12.2: the interpolation target and the client ticks left to reach it (`None`
    /// when the drawn position is not interpolating or the view is off).
    #[must_use]
    pub fn interpolation(&self) -> Option<([f64; 3], u8)> {
        let c = self.client.as_ref()?;
        (c.steps > 0
            && matches!(
                c.lerp,
                crate::drawn::Lerp::Player | crate::drawn::Lerp::Living
            ))
        .then_some((c.target, c.steps))
    }

    /// Estimated velocity in blocks per tick: the change between the last two server positions
    /// divided by the ticks between them (players are often updated every 2 ticks). It is not
    /// reset when the updates stop (compare [`Entity::position_tick`] with the current tick).
    /// `None` without the client view (living entities only).
    #[must_use]
    pub fn estimated_velocity(&self) -> Option<[f64; 3]> {
        self.client.as_ref().map(|c| c.velocity())
    }

    /// The tick (the clock the client sets with `Entities::set_tick`; the ghast client uses
    /// `TickContext::tick`) of the last server position change (the spawn tick before the
    /// first one). `None` without the client view (living entities only).
    #[must_use]
    pub fn position_tick(&self) -> Option<u64> {
        self.client.as_ref().map(|c| c.moved)
    }

    /// The tick this entity spawned (a re-spawn with the same id is a new entity with a new
    /// spawn tick). `None` without the client view (living entities only).
    #[must_use]
    pub fn spawn_tick(&self) -> Option<u64> {
        self.client.as_ref().map(|c| c.spawned)
    }

    /// The tick of the last hurt (1.8: entity status 2; 1.12 / 1.16 also the thorns, drowning,
    /// burning and berry-bush statuses; 26.x the damage event). `None` before the first one and
    /// without the client view (living entities only).
    #[must_use]
    pub fn last_hurt_tick(&self) -> Option<u64> {
        self.client.as_ref()?.hurt
    }

    /// The tracked server position in packet units (`tracedX` ...): 1.8 1/32 blocks, 1.12 1/4096
    /// blocks (relative moves add to it even while the bot steers the entity). Not kept in 1.16
    /// and later (1.16: `[0; 3]`, or the tracked position's `f64` bits for an entity the client
    /// simulates, `v1_16_5::Tracker::client_simulated`).
    #[must_use]
    pub fn traced(&self) -> [i64; 3] {
        self.traced
    }

    /// 1.8 only: the raw server position in 1/32 blocks (`[0; 3]` in 1.12 and 1.16).
    #[must_use]
    pub fn fixed_position(&self) -> [i32; 3] {
        if self.era == Era::V1_8 {
            self.traced.map(|t| t as i32)
        } else {
            [0; 3]
        }
    }

    /// Body yaw in degrees as vanilla computes it from the angle byte (`b * 360 / 256f`).
    #[must_use]
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// Pitch in degrees.
    #[must_use]
    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    /// Head yaw in degrees (from `entity_head_rotation`; mobs also at spawn).
    #[must_use]
    pub fn head_yaw(&self) -> f32 {
        self.head_yaw
    }

    /// Last velocity the server sent (blocks per tick), from the spawn packet or
    /// `entity_velocity`. Not integrated over time.
    #[must_use]
    pub fn velocity(&self) -> [f64; 3] {
        self.velocity
    }

    /// On-ground flag of the last movement packet.
    #[must_use]
    pub fn on_ground(&self) -> bool {
        self.on_ground
    }

    /// Spawn data: object data (1.8 objects / 1.16 `spawn_entity`), experience orb value,
    /// painting direction.
    #[must_use]
    pub fn data(&self) -> i32 {
        // Paintings keep their motive's size above the direction byte.
        if matches!(
            self.ty,
            EntityType::Painting | EntityType::Registry(PAINTING_1_16)
        ) {
            return self.data & 0xff;
        }
        self.data
    }

    /// Entity this one rides.
    #[must_use]
    pub fn vehicle(&self) -> Option<i32> {
        self.rides().then_some(self.vehicle_id)
    }

    /// Entities riding this one (1.8: at most one).
    #[must_use]
    pub fn passengers(&self) -> &[i32] {
        self.links.as_ref().map_or(&[], |l| &l.passengers)
    }

    /// Entity holding this one's leash.
    #[must_use]
    pub fn leash_holder(&self) -> Option<i32> {
        self.links.as_ref().and_then(|l| l.leash_holder)
    }

    /// Metadata. Without [`Config::metadata`](crate::Config) at most the few values the boxes
    /// and [`Entity::item`] read.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        &self.meta
    }

    /// Equipment slot (see [`EQUIPMENT_SLOTS`]); `None` if never sent or empty.
    #[must_use]
    pub fn equipment(&self, slot: usize) -> Option<&Item> {
        self.equipment.as_ref()?.get(slot)?.as_ref()
    }

    /// The number a slot has in this entity's version ([`Entity::equipment`]).
    fn slot_index(&self, slot: EquipmentSlot) -> Option<usize> {
        let i = slot as usize;
        match (self.era, slot) {
            // 1.8: held, boots, leggings, chestplate, helmet.
            (Era::V1_8, EquipmentSlot::MainHand) => Some(0),
            (Era::V1_8, _) => (2..6).contains(&i).then(|| i - 1),
            (Era::V1_12 | Era::V1_16, _) => (i < 6).then_some(i),
            _ => Some(i),
        }
    }

    /// What the entity has in a slot, on every version (with [`crate::Config::equipment`]); `None`
    /// if never sent, empty, or a slot the version does not have.
    #[must_use]
    pub fn equipment_in(&self, slot: EquipmentSlot) -> Option<&Item> {
        self.equipment(self.slot_index(slot)?)
    }

    /// 26.x with [`crate::Config::item_data`]: the data components of the item in a slot, `None`
    /// when it has none beyond its type's. (Older versions: [`Item::nbt`].)
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    #[must_use]
    pub fn equipment_components(&self, slot: EquipmentSlot) -> Option<&ComponentPatch> {
        let i = self.slot_index(slot)?;
        let gear = &self.links.as_ref()?.gear;
        (gear.iter().find(|(s, _)| usize::from(*s) == i)).map(|(_, c)| c)
    }

    /// Replaces the components kept for a slot.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) fn set_gear(&mut self, slot: u8, c: Option<ComponentPatch>) {
        if let Some(l) = &mut self.links {
            l.gear.retain(|(s, _)| *s != slot);
        }
        match c {
            Some(c) => self.links_mut().gear.push((slot, c)),
            None => self.tidy_links(),
        }
    }

    /// 26.x: the stack of an item entity with its data components (always kept for item
    /// entities). `None` for other entities and versions ([`Entity::item`]).
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    #[must_use]
    pub fn item_stack(&self) -> Option<&ghast_protocol::types::slot::v775::ItemStack> {
        match self.era {
            #[cfg(feature = "v26_1")]
            Era::V26 => crate::v26_1::item_stack(self),
            #[cfg(feature = "v26_2")]
            Era::V26_2 => crate::v26_2::item_stack(self),
            #[cfg(feature = "v26_3")]
            Era::V26_3 => crate::v26_3::item_stack(self),
            #[cfg(feature = "v26_4")]
            Era::V26_4 => crate::v26_4::item_stack(self),
            _ => None,
        }
    }

    /// The health of a living entity as the server last sent it (with
    /// [`crate::Config::metadata`]); `None` for others and before the server sent one. Many
    /// servers send other players' health as a fixed number.
    #[must_use]
    pub fn health(&self) -> Option<f32> {
        if !self.living {
            return None;
        }
        let index = match self.era {
            Era::V1_8 => 6,
            Era::V1_12 => 7,
            Era::V1_16 => 8,
            Era::V26 | Era::V26_2 | Era::V26_3 | Era::V26_4 => 9,
        };
        self.meta.float(index)
    }

    /// The maximum health of a living entity (with [`crate::Config::max_health`]; 20 where the
    /// server sent none), `None` for others.
    #[must_use]
    pub fn max_health(&self) -> Option<f32> {
        self.living.then(|| {
            (self.links.as_ref())
                .and_then(|l| l.max_health)
                .map_or(20.0, |[v, _]| v)
        })
    }

    /// Active effects as last reported.
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        self.links.as_ref().map_or(&[], |l| &l.effects)
    }

    /// The effect with this id (classic numbering, see [`Effect::id`]), if active.
    #[must_use]
    pub fn effect(&self, id: i32) -> Option<&Effect> {
        self.effects().iter().find(|e| e.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `set_from` is `set` applied in order: overwrites, new indices appended once, the last
    /// duplicate wins, refused indices are skipped; the block is exact-size.
    #[test]
    fn metadata_set_from_matches_set() {
        let batches: [&[(u8, i8)]; 4] = [
            &[(0, 1), (9, 2), (0, 3)],
            &[(9, 4)],
            &[(5, 5), (2, 6), (5, 7), (9, 8)],
            &[(7, 9), (3, 10)],
        ];
        let keep = |i: u8| i != 3;
        let (mut a, mut b) = (Metadata::default(), Metadata::default());
        for batch in batches {
            let mut src: Vec<(u8, MetaValue)> = batch
                .iter()
                .map(|&(i, v)| (i, MetaValue::Byte(v)))
                .collect();
            for (i, v) in src.clone() {
                if keep(i) {
                    a.set(i, v);
                }
            }
            b.set_from(&mut src, keep);
            assert!(src.is_empty());
            assert_eq!(a, b);
        }
        let got: Vec<(u8, i8)> = b
            .iter()
            .map(|(i, v)| match v {
                MetaValue::Byte(x) => (i, *x),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(got, [(0, 3), (9, 8), (5, 7), (2, 6), (7, 9)]);
        assert_eq!(b.heap_bytes(), 5 * std::mem::size_of::<(u8, MetaValue)>());
        b.clear();
        assert!(b.is_empty() && b.heap_bytes() == 0);
    }

    #[test]
    fn links_are_freed_when_empty() {
        let mut e = Entity::new(1, EntityType::Player);
        e.set_vehicle(None);
        e.set_leash_holder(None);
        e.clear_effects();
        assert!(e.links.is_none());
        e.set_vehicle(Some(2));
        e.push_passenger(3);
        assert_eq!((e.vehicle(), e.passengers()), (Some(2), &[3][..]));
        e.set_vehicle(None);
        e.remove_passenger(3);
        assert!(e.links.is_none());
        assert_eq!(e.take_passengers(), Vec::<i32>::new());
    }
}
