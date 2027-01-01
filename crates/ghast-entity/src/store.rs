//! Version-independent entity store shared by the per-version trackers.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use ghast_protocol::chat::Component;
use uuid::Uuid;

use crate::entity::{Entity, EntityClass, EntityType, MetaValue};

/// What the tracker keeps. Everything off costs nothing beyond position tracking; packets for a
/// disabled part are not parsed (and the client should not even decode them, see the version
/// modules' packet id lists).
///
/// `#[non_exhaustive]`: build it from [`Config::default`] with the `with_*` methods:
///
/// ```
/// let c = ghast_entity::Config::default().with_equipment(false).with_skins(true);
/// assert!(c.metadata && !c.equipment && c.skins);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Config {
    /// Entity metadata (flags, health, item of item entities, names, ...). Default `true`.
    pub metadata: bool,
    /// Equipment. Default `true`.
    pub equipment: bool,
    /// Status effects. Default `true`.
    pub effects: bool,
    /// Tab list (`player_info`). Default `true`.
    pub player_list: bool,
    /// Queue [`Event`]s for [`Entities::drain_events`]. Default `false`.
    pub events: bool,
    /// Keep the base64 `"textures"` profile property (skin / cape URLs) of tab-list entries in
    /// [`PlayerInfo::textures`]. Default `false`: properties are skipped without allocating.
    pub skins: bool,
    /// With [`Config::player_list`] off: still read the tab list, but keep only each entry's
    /// profile name and game mode (inline, about 50 bytes per entry; no [`PlayerInfo`]). That is
    /// what vanilla needs from it for entities: [`Entities::player_name`] (team rules use the
    /// scoreboard name), spectators (not pickable, not pushed, never on the ground) and, on
    /// 26.x, refusing a player spawn whose profile is not in the tab list. Ignored when
    /// [`Config::player_list`] is on (the full list answers the same questions). Default `false`.
    pub player_names: bool,
    /// The client view of the other entities: what the vanilla client draws and picks
    /// ([`Entity::drawn_position`], [`Entity::drawn_bounding_box`]) and the per-entity clocks
    /// ([`Entity::position_tick`], [`Entity::spawn_tick`], [`Entity::last_hurt_tick`],
    /// [`Entity::estimated_velocity`]); the same switch as each tracker's
    /// `track_client_motion`. One small heap block per living entity. Default `false`.
    pub client_motion: bool,
    /// Entity types (`minecraft:entity_type` registry ids of the tracker's version) whose
    /// equipment and status effects are kept even with [`Config::equipment`] /
    /// [`Config::effects`] off: the packets of other types are dropped after their entity id
    /// (one map lookup). Modern (26.x) trackers only; the older ones ignore it. Default empty.
    pub kept_types: &'static [u16],
    /// Entity types (`minecraft:entity_type` registry ids of the tracker's version) whose client
    /// copy keeps its own motion between the server's packets ([`Entities::client_motion`]):
    /// set by the spawn, `set_entity_motion` and teleport packets, slowed by 0.98 on each tick
    /// without a running interpolation and cut under 0.003 per axis (`LivingEntity.aiStep`),
    /// pushed by the local player (`Tracker::push_motion` of the modern trackers). What a mount carries into the
    /// first tick the bot rides it. Modern (26.x) trackers only. Default empty.
    pub motion_types: &'static [u16],
    /// 26.x: keep the data components of the equipment too ([`Entity::equipment_components`]:
    /// enchantments, trims, dyes, a head's profile ...); without it [`Entity::equipment`] has the
    /// items and counts only. The older versions always keep an item's NBT. Default `false`.
    pub item_data: bool,
    /// Keep the maximum health of living entities ([`Entity::max_health`], read from the
    /// attributes the server sends when they appear). Default `false`.
    pub max_health: bool,
}

impl Config {
    /// Sets [`Config::client_motion`].
    #[must_use]
    pub const fn with_client_motion(mut self, on: bool) -> Self {
        self.client_motion = on;
        self
    }

    /// Sets [`Config::metadata`].
    #[must_use]
    pub const fn with_metadata(mut self, on: bool) -> Self {
        self.metadata = on;
        self
    }

    /// Sets [`Config::equipment`].
    #[must_use]
    pub const fn with_equipment(mut self, on: bool) -> Self {
        self.equipment = on;
        self
    }

    /// Sets [`Config::effects`].
    #[must_use]
    pub const fn with_effects(mut self, on: bool) -> Self {
        self.effects = on;
        self
    }

    /// Sets [`Config::player_list`].
    #[must_use]
    pub const fn with_player_list(mut self, on: bool) -> Self {
        self.player_list = on;
        self
    }

    /// Sets [`Config::events`].
    #[must_use]
    pub const fn with_events(mut self, on: bool) -> Self {
        self.events = on;
        self
    }

    /// Sets [`Config::skins`].
    #[must_use]
    pub const fn with_skins(mut self, on: bool) -> Self {
        self.skins = on;
        self
    }

    /// Sets [`Config::kept_types`].
    #[must_use]
    pub const fn with_kept_types(mut self, types: &'static [u16]) -> Self {
        self.kept_types = types;
        self
    }

    /// Sets [`Config::motion_types`].
    #[must_use]
    pub const fn with_motion_types(mut self, types: &'static [u16]) -> Self {
        self.motion_types = types;
        self
    }

    /// Sets [`Config::item_data`].
    #[must_use]
    pub const fn with_item_data(mut self, on: bool) -> Self {
        self.item_data = on;
        self
    }

    /// Sets [`Config::max_health`].
    #[must_use]
    pub const fn with_max_health(mut self, on: bool) -> Self {
        self.max_health = on;
        self
    }

    /// Sets [`Config::player_names`].
    #[must_use]
    pub const fn with_player_names(mut self, on: bool) -> Self {
        self.player_names = on;
        self
    }

    /// `true` when the tracker reads the tab list (full or names only): its packets
    /// (`PLAYER_LIST_IDS` of the version module) must reach the tracker.
    #[must_use]
    pub const fn reads_tab_list(&self) -> bool {
        self.player_list || self.player_names
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            metadata: true,
            equipment: true,
            effects: true,
            player_list: true,
            events: false,
            skins: false,
            player_names: false,
            client_motion: false,
            kept_types: &[],
            motion_types: &[],
            item_data: false,
            max_health: false,
        }
    }
}

/// A change notification (only queued with [`Config::events`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// A new entity (or a replacement for an existing id).
    Spawned(i32),
    /// An entity was removed (destroy, pickup, world change).
    Removed {
        /// Id.
        id: i32,
        /// Its type.
        ty: EntityType,
    },
    /// Server position or rotation changed (movement, teleport).
    Moved(i32),
    /// Velocity changed.
    Velocity(i32),
    /// `entity_status` (e.g. 2 hurt, 3 death).
    Status {
        /// Id.
        id: i32,
        /// Status byte.
        status: i8,
    },
    /// Metadata changed.
    Metadata(i32),
    /// An entity was hurt: 1.8 – 1.16.5 the hurt statuses (2; 1.12+ also 33 thorns, 36
    /// drowning, 37 burning; 1.16 44 sweet berry bush, each also queued as [`Event::Status`]),
    /// 26.x a living entity's `damage_event`. The bot's own entity included.
    Hurt {
        /// Id.
        id: i32,
        /// 26.x: the entity that caused the damage (the shooter for projectiles), if any;
        /// always `None` before 26.x (the status carries no source).
        attacker: Option<i32>,
    },
    /// Equipment changed.
    Equipment(i32),
    /// Effects changed.
    Effects(i32),
    /// Riding changed: `id` now rides `vehicle`. Getting off is told on every version, also when
    /// the vehicle is removed (then before its [`Event::Removed`]) or the world changes, but not
    /// for a rider that is removed itself; a move to another vehicle is one event.
    Mounted {
        /// Rider.
        id: i32,
        /// Vehicle (`None` = dismounted).
        vehicle: Option<i32>,
    },
    /// An item / orb / arrow was picked up (`collector` may be the bot).
    Collected {
        /// Picked-up entity.
        collected: i32,
        /// Collector.
        collector: i32,
    },
    /// The same pickup as [`Event::Collected`] (queued right after it, before the
    /// [`Event::Removed`] it may cause), with what was taken: the amount, the item stack, the
    /// collector resolved the way the client does it.
    PickedUp(Pickup),
    /// The tab list changed.
    PlayerList,
    /// A tracked entity swung its arm (`animation` / `animate`: 1.8 action 0; 1.9+ action 0
    /// the main hand, 3 the off hand) — the server's echo of an attack, a dig or a use.
    Swing {
        /// Id.
        id: i32,
        /// The off hand's swing (1.9+).
        off_hand: bool,
    },
}

/// A pickup packet (`collect` / `take_item_entity`) for a tracked entity, with what the client
/// held before it ([`Event::PickedUp`]; `#[non_exhaustive]`: read-only for callers, fields may
/// be added).
///
/// ```
/// use ghast_entity::Event;
/// # fn f(events: &[Event]) {
/// for ev in events {
///     if let Event::PickedUp(p) = ev
///         && p.by_self
///         && let Some((item, count)) = p.item
///     {
///         let taken = p.amount.unwrap_or(count);
///         println!("we picked up {taken} of item {item} (entity {})", p.collected);
///     }
/// }
/// # }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Pickup {
    /// The picked-up entity.
    pub collected: i32,
    /// The collector's id as sent.
    pub collector: i32,
    /// The collector is the bot: its own id, or an id the client does not know (the vanilla
    /// client then animates the pickup towards its own player).
    pub by_self: bool,
    /// The picked-up entity's type.
    pub ty: EntityType,
    /// Its class (an item, an experience orb, an arrow is an [`EntityClass::Object`]).
    pub class: EntityClass,
    /// The packet's count (1.12+): an item's server stack size, 1 for an orb or an arrow.
    /// `None` on 1.8, whose packet carries none. The server sends the count its stack had before
    /// the pickup, so it can exceed what was taken when the inventory took only a part.
    pub amount: Option<i32>,
    /// An item entity's stack before the packet: the version's raw item id and the count (`None`
    /// for other entities, and on 1.8 / 1.12 without [`Config::metadata`], which keeps no stack).
    pub item: Option<(i32, i32)>,
    /// The packet removed the entity (always on 1.8 / 1.12 and for anything but items on
    /// 1.16.5; on 26.x not for orbs, which the server removes itself; an item stays while its
    /// stack is not empty).
    pub removed: bool,
}

/// A tab-list entry (`#[non_exhaustive]`: read-only for callers, fields may be added).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlayerInfo {
    /// Profile name.
    pub name: Box<str>,
    /// Game mode.
    pub game_mode: i32,
    /// Latency in ms.
    pub ping: i32,
    /// Display name (raw chat JSON), if set (1.8 – 1.16; see
    /// [`PlayerInfo::display_name_nbt`] for 26.1).
    pub display_name: Option<Box<str>>,
    /// The base64 `"textures"` profile property as sent (only with [`Config::skins`]; its
    /// signature is not kept). Decoded it is JSON with the skin and cape URLs.
    pub textures: Option<Box<str>>,
    /// 26.1: the display name as its raw network NBT text component, if set.
    pub display_name_nbt: Option<bytes::Bytes>,
    /// Shown in the tab list (26.1 `UPDATE_LISTED`; always `true` before 26.1).
    pub listed: bool,
    /// 26.1 tab list order (`UPDATE_LIST_ORDER`; 0 before).
    pub list_order: i32,
    /// 26.x: the tab list draws the face with the skin's hat layer (`UPDATE_HAT`; `true` until
    /// the server says otherwise, and before 26.x, where the client asks the player's entity).
    pub show_hat: bool,
    /// Which tab list object this is (26.1 player entities keep the one they first saw).
    pub(crate) generation: u32,
}

impl PlayerInfo {
    /// The display name as the server sent it, on every version: `to_json` reads it as JSON
    /// (`None`: the profile name, with the team's prefix and suffix).
    #[must_use]
    pub fn display_name_component(&self) -> Option<Component> {
        if let Some(b) = &self.display_name_nbt {
            let nbt = ghast_protocol::nbt::AnonNbt::from_bytes(b.clone()).ok()?;
            return Some(Component::from_nbt(nbt));
        }
        self.display_name.as_deref().map(Component::from_json)
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct IdHasher(u64);

impl Hasher for IdHasher {
    #[inline]
    fn finish(&self) -> u64 {
        let h = self.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^ (h >> 29)
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 << 8) | u64::from(b);
        }
    }

    #[inline]
    fn write_i32(&mut self, v: i32) {
        self.0 = u64::from(v as u32);
    }

    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.0 = v;
    }

    #[inline]
    fn write_u128(&mut self, v: u128) {
        self.0 = (v as u64) ^ ((v >> 64) as u64);
    }
}

pub(crate) type Fast<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;

/// Gives memory back once a map holds less than a quarter of its capacity (a crowd left):
/// shrinks to twice the live entries, so it neither keeps a peak's table forever nor rehashes
/// back and forth around one size. Small maps are left alone.
#[inline]
pub(crate) fn shrink_map<K: Eq + std::hash::Hash, V>(m: &mut Fast<K, V>) {
    let cap = m.capacity();
    if cap > 64 && m.len() * 4 < cap {
        m.shrink_to(m.len() * 2);
    }
}

/// Call after an insert into `m`, with its `capacity()` before the insert (or after the last
/// insert). hashbrown grows a table whose free slots ran out even when many of them are only
/// deletion markers (ids that came and went), so a steady crowd with fresh ids doubles the
/// table. A growth at least doubles `capacity()`; a real one leaves the table just over half
/// full, one that leaves it at most half full was forced by markers and is undone at once: the
/// table is rebuilt at its live size, which also drops the markers.
#[inline]
pub(crate) fn after_insert<K: Eq + std::hash::Hash, V>(m: &mut Fast<K, V>, old_cap: usize) {
    let cap = m.capacity();
    if cap >= 2 * old_cap.max(1) && m.len() * 2 <= cap {
        compact(m);
    }
}

#[cold]
#[inline(never)]
fn compact<K: Eq + std::hash::Hash, V>(m: &mut Fast<K, V>) {
    m.shrink_to(m.len());
}

/// A tab-list entry as [`Config::player_names`] keeps it: the profile name inline (a name longer
/// than [`TabLite::INLINE`] bytes lives in `Entities::long_names`), the game mode and the tab
/// list object generation (26.x).
#[derive(Clone, Copy, Debug)]
pub(crate) struct TabLite {
    name: [u8; TabLite::INLINE],
    /// Name length, or [`TabLite::LONG`].
    len: u8,
    pub(crate) game_mode: i32,
    pub(crate) generation: u32,
}

impl TabLite {
    /// Inline name bytes (vanilla profile names are at most 16 characters).
    const INLINE: usize = 23;
    const LONG: u8 = u8::MAX;
}

/// What the tab list says about one profile (full or names-only list).
#[derive(Clone, Copy, Debug)]
pub(crate) struct TabRef<'a> {
    pub(crate) name: &'a str,
    pub(crate) game_mode: i32,
    pub(crate) generation: u32,
}

/// The tab lists of an [`Entities`] (borrowed field by field, so a caller can hold them while
/// it changes entities).
#[derive(Clone, Copy)]
pub(crate) struct Tabs<'a> {
    pub(crate) players: &'a Fast<Uuid, PlayerInfo>,
    pub(crate) lite: &'a Fast<Uuid, TabLite>,
    pub(crate) long_names: &'a Fast<Uuid, Box<str>>,
}

impl<'a> Tabs<'a> {
    /// The entry of `uuid`.
    #[inline]
    pub(crate) fn get(self, uuid: &Uuid) -> Option<TabRef<'a>> {
        if let Some(p) = self.players.get(uuid) {
            return Some(TabRef {
                name: &p.name,
                game_mode: p.game_mode,
                generation: p.generation,
            });
        }
        if self.lite.is_empty() {
            return None;
        }
        let t = self.lite.get(uuid)?;
        let name = if t.len == TabLite::LONG {
            self.long_names.get(uuid).map_or("", |n| &**n)
        } else {
            std::str::from_utf8(&t.name[..usize::from(t.len)]).unwrap_or("")
        };
        Some(TabRef {
            name,
            game_mode: t.game_mode,
            generation: t.generation,
        })
    }
}

/// The tracked entities and tab list (queries are the same for every version).
#[derive(Clone, Debug, Default)]
pub struct Entities {
    pub(crate) map: Fast<i32, Entity>,
    pub(crate) self_id: Option<i32>,
    pub(crate) config: Config,
    pub(crate) events: Vec<Event>,
    pub(crate) players: Fast<Uuid, PlayerInfo>,
    /// The names-only tab list ([`Config::player_names`] without [`Config::player_list`]).
    pub(crate) lite: Fast<Uuid, TabLite>,
    /// Names-only entries whose name does not fit inline.
    pub(crate) long_names: Fast<Uuid, Box<str>>,
    pub(crate) scratch: Vec<(u8, MetaValue)>,
    /// Set once any leash link exists (skips the leash scan on removal otherwise).
    pub(crate) any_leash: bool,
    /// How many tracked entities ride a vehicle (never below the true count; a tick with none
    /// skips every passenger path).
    pub(crate) riders: u32,
    /// The tracker's protocol family (selects the vanilla size table).
    pub(crate) era: crate::entity::Era,
    /// Modern trackers: a living mount the bot steers (the client set it; vanilla moves it
    /// itself and ignores the server's relative moves of it).
    pub(crate) steered: Option<i32>,
    /// Last tab list object generation handed out.
    pub(crate) generations: u32,
    /// [`Entities::players_revision`].
    pub(crate) tab_revision: u64,
    /// The client's tick clock ([`Entities::set_tick`]).
    pub(crate) now: u64,
    /// The client view is on (`track_client_motion`): living entities carry their drawn state
    /// and clocks.
    pub(crate) client_motion: bool,
    /// Entities whose drawn state still changes on the next client tick (interpolation steps
    /// left): a tick without any visits nothing.
    pub(crate) lerping: u32,
    /// The client view's chunk-section list counter (spawns and section changes).
    pub(crate) order_seq: u32,
    /// Scratch for the entities that changed sections in a tick.
    pub(crate) order_scratch: Vec<(u32, i32, [i32; 3])>,
    /// 1.8 with the client view: ageable mobs whose new age the next client tick scales them to
    /// (`v1_8::age_changed`).
    pub(crate) resize_pending: Vec<i32>,
    /// 26.3: the stepped interpolations of living entities, by id (empty for other versions).
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) stepped: Fast<i32, crate::modern_state::Stepped>,
    /// 26.3: the sleeping positions of living entities, by id (only kept until the entity's
    /// first tick checks its bed; empty for other versions).
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) sleeping: Fast<i32, [i32; 3]>,
    /// The client copies' own motion of the [`Config::motion_types`] entities, by id (only
    /// non-zero ones are kept).
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) motions: Fast<i32, [f64; 3]>,
    /// Camels' `LAST_POSE_CHANGE_TICK` by id (read with metadata tracking off too; only
    /// non-zero ones are kept).
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) camel_pose: Fast<i32, i64>,
}

impl Entities {
    pub(crate) fn new(config: Config) -> Self {
        // (no two trackers of a process count in the same range)
        static TRACKERS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let tracker = TRACKERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Entities {
            config,
            tab_revision: u64::from(tracker) << 32,
            client_motion: config.client_motion,
            ..Default::default()
        }
    }

    /// The entity with this id (including the bot's own entry, see [`Entities::self_id`]).
    #[inline]
    #[must_use]
    pub fn get(&self, id: i32) -> Option<&Entity> {
        self.map.get(&id)
    }

    /// Number of tracked entities (including the bot's own entry).
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// `true` when nothing is tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Other entities (the bot's own entry is skipped), arbitrary order.
    pub fn iter(&self) -> impl Iterator<Item = &Entity> {
        let me = self.self_id;
        self.map.values().filter(move |e| Some(e.id) != me)
    }

    /// The bot's own entity id (from `login`). Its entry carries metadata, equipment, riding
    /// state and effects as far as the [`Config`] keeps them, but **no position**: the client
    /// owns its own position. The ghast client tracks entities with [`Config::effects`] and
    /// [`Config::equipment`] off: use `TickContext::effects` for the bot's own effects.
    #[must_use]
    pub fn self_id(&self) -> Option<i32> {
        self.self_id
    }

    /// The bot's own entry (see [`Entities::self_id`] for what it carries).
    #[must_use]
    pub fn me(&self) -> Option<&Entity> {
        self.map.get(&self.self_id?)
    }

    /// Entities whose server position is within `radius` of `p` (linear scan).
    pub fn within(&self, p: [f64; 3], radius: f64) -> impl Iterator<Item = &Entity> {
        let r2 = radius * radius;
        self.iter().filter(move |e| {
            let d = [e.pos[0] - p[0], e.pos[1] - p[1], e.pos[2] - p[2]];
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= r2
        })
    }

    /// Alias of [`Entities::within`].
    pub fn near(&self, p: [f64; 3], radius: f64) -> impl Iterator<Item = &Entity> {
        self.within(p, radius)
    }

    /// The tab list.
    #[must_use]
    pub fn player_info(&self, uuid: &Uuid) -> Option<&PlayerInfo> {
        self.players.get(uuid)
    }

    /// All tab-list entries.
    pub fn players(&self) -> impl Iterator<Item = (&Uuid, &PlayerInfo)> {
        self.players.iter()
    }

    /// A number that is another one after every packet about the tab list, and in every new
    /// tracker: equal to the last one read means nothing changed. Good for that comparison only.
    /// (A full server sends latencies all the time.)
    #[must_use]
    pub fn players_revision(&self) -> u64 {
        self.tab_revision
    }

    /// The tab list changed: its counter and event.
    #[inline]
    pub(crate) fn tab_changed(&mut self) {
        self.tab_revision = self.tab_revision.wrapping_add(1);
        self.event(Event::PlayerList);
    }

    /// Name of a player entity (from the tab list: the full one, or the names-only one of
    /// [`Config::player_names`]).
    #[must_use]
    pub fn player_name(&self, id: i32) -> Option<&str> {
        let e = self.map.get(&id)?;
        e.is_player()
            .then(|| self.tab(&e.uuid).map(|t| t.name))
            .flatten()
    }

    /// Profile name of a tab-list entry (full list or names only).
    #[must_use]
    pub fn tab_name(&self, uuid: &Uuid) -> Option<&str> {
        self.tab(uuid).map(|t| t.name)
    }

    /// The motion (`getDeltaMovement`) of the client copy of entity `id` when its type is one of
    /// [`Config::motion_types`]: zero once it has run out (or was never set), `None` for other
    /// types and unknown ids. Modern (26.x) trackers only.
    #[must_use]
    pub fn client_motion(&self, id: i32) -> Option<[f64; 3]> {
        let e = self.map.get(&id)?;
        let EntityType::Registry(t) = e.ty else {
            return None;
        };
        if !self.config.motion_types.contains(&t) {
            return None;
        }
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if let Some(v) = self.motions.get(&id) {
            return Some(*v);
        }
        Some([0.0; 3])
    }

    /// The local player pushed entity `id`: `delta` (x, z) is added to its client motion, for
    /// a [`Config::motion_types`] entity (others: nothing).
    pub(crate) fn push_motion(&mut self, id: i32, delta: [f64; 2]) {
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if self.client_motion(id).is_some() {
            let v = self.motions.entry(id).or_insert([0.0; 3]);
            let n = [v[0] + delta[0], v[1], v[2] + delta[1]];
            if n.iter().all(|c| c.is_finite()) {
                *v = n;
            }
            if let Some(e) = self.map.get_mut(&id) {
                e.m.set_flag(crate::modern_state::st::SETTLED, false);
            }
        }
        #[cfg(not(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        )))]
        let _ = (id, delta);
    }

    /// Sets the client motion of a [`Config::motion_types`] entity (`setDeltaMovement`).
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) fn set_motion(&mut self, id: i32, ty: EntityType, v: [f64; 3]) {
        let EntityType::Registry(t) = ty else {
            return;
        };
        if !self.config.motion_types.contains(&t) {
            return;
        }
        if v.iter().all(|c| c.to_bits() == 0) {
            self.motions.remove(&id);
        } else {
            self.motions.insert(id, v);
        }
    }

    /// The uuid of the tab-list entry (full list or names only) with profile name `name`.
    #[must_use]
    pub fn tab_uuid(&self, name: &str) -> Option<Uuid> {
        let tabs = self.tabs();
        self.players
            .keys()
            .chain(self.lite.keys())
            .find(|u| tabs.get(u).is_some_and(|t| t.name == name))
            .copied()
    }

    /// Game mode of a tab-list entry (full list or names only).
    #[must_use]
    pub fn tab_game_mode(&self, uuid: &Uuid) -> Option<i32> {
        self.tab(uuid).map(|t| t.game_mode)
    }

    /// 26.x: the generation of `uuid`'s tab-list object (a new number each time the server
    /// adds the entry): a player entity that looked its entry up keeps reading that object
    /// (`v26_x::tab_generation`) while it is in the list.
    #[must_use]
    pub fn tab_generation(&self, uuid: &Uuid) -> Option<u32> {
        self.tab(uuid).map(|t| t.generation)
    }

    /// Number of tab-list entries kept (full list or names only).
    #[must_use]
    pub fn tab_len(&self) -> usize {
        self.players.len() + self.lite.len()
    }

    /// The names-only list is in use.
    #[inline]
    pub(crate) fn lite_mode(&self) -> bool {
        !self.config.player_list && self.config.player_names
    }

    /// The tab-list entry of `uuid` (full or names only).
    #[inline]
    pub(crate) fn tab(&self, uuid: &Uuid) -> Option<TabRef<'_>> {
        self.tabs().get(uuid)
    }

    /// The tab lists, borrowed apart from the entity map.
    #[inline]
    pub(crate) fn tabs(&self) -> Tabs<'_> {
        Tabs {
            players: &self.players,
            lite: &self.lite,
            long_names: &self.long_names,
        }
    }

    /// `true` when the tab list (full or names only) has `uuid`.
    #[inline]
    pub(crate) fn tab_has(&self, uuid: &Uuid) -> bool {
        self.players.contains_key(uuid) || self.lite.contains_key(uuid)
    }

    /// Adds a names-only entry unless `uuid` has one (vanilla's `putIfAbsent`; 1.8 – 1.16
    /// replace, `replace` = true). Returns `true` when an entry was added.
    pub(crate) fn lite_add(
        &mut self,
        uuid: Uuid,
        name: &str,
        game_mode: i32,
        generation: u32,
        replace: bool,
    ) -> bool {
        if !replace && self.lite.contains_key(&uuid) {
            return false;
        }
        let mut t = TabLite {
            name: [0; TabLite::INLINE],
            len: TabLite::LONG,
            game_mode,
            generation,
        };
        if name.len() <= TabLite::INLINE {
            t.name[..name.len()].copy_from_slice(name.as_bytes());
            t.len = name.len() as u8;
            if self.long_names.remove(&uuid).is_some() {
                shrink_map(&mut self.long_names);
            }
        } else {
            self.long_names.insert(uuid, Box::from(name));
        }
        let cap = self.lite.capacity();
        self.lite.insert(uuid, t);
        after_insert(&mut self.lite, cap);
        true
    }

    /// Removes `uuid` from the tab list (full or names only): its game mode and generation.
    pub(crate) fn tab_remove(&mut self, uuid: &Uuid) -> Option<(i32, u32)> {
        if let Some(p) = self.players.remove(uuid) {
            shrink_map(&mut self.players);
            return Some((p.game_mode, p.generation));
        }
        let t = self.lite.remove(uuid)?;
        if t.len == TabLite::LONG && self.long_names.remove(uuid).is_some() {
            shrink_map(&mut self.long_names);
        }
        shrink_map(&mut self.lite);
        Some((t.game_mode, t.generation))
    }

    /// Sets the game mode of a names-only entry.
    #[inline]
    pub(crate) fn lite_game_mode(&mut self, uuid: &Uuid, game_mode: i32) {
        if let Some(t) = self.lite.get_mut(uuid) {
            t.game_mode = game_mode;
        }
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> Config {
        self.config
    }

    /// Takes the queued events (keeps the buffer's capacity).
    pub fn drain_events(&mut self) -> std::vec::Drain<'_, Event> {
        self.events.drain(..)
    }

    /// Drops the oldest queued events beyond the newest `keep` and tells how many: for an owner
    /// that goes on applying packets while nobody drains the queue.
    pub fn trim_events(&mut self, keep: usize) -> usize {
        let extra = self.events.len().saturating_sub(keep);
        if extra > 0 {
            self.events.drain(..extra);
        }
        extra
    }

    /// Removes every entity (keeps the tab list and the bot's id).
    pub fn clear(&mut self) {
        if self.config.events {
            let me = self.self_id;
            if let Some(id) = me
                && self.map.get(&id).is_some_and(Entity::rides)
            {
                self.events.push(Event::Mounted { id, vehicle: None });
            }
            self.events.extend(
                self.map
                    .values()
                    .filter(|e| Some(e.id) != me)
                    .map(|e| Event::Removed { id: e.id, ty: e.ty }),
            );
        }
        let me = self.self_id.and_then(|id| self.map.remove(&id));
        self.map.clear();
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        {
            self.stepped.clear();
            shrink_map(&mut self.stepped);
            self.sleeping.clear();
            shrink_map(&mut self.sleeping);
            self.motions.clear();
            shrink_map(&mut self.motions);
            self.camel_pose.clear();
            shrink_map(&mut self.camel_pose);
        }
        self.lerping = 0;
        shrink_map(&mut self.map);
        self.riders = 0;
        if let Some(mut me) = me {
            me.set_vehicle(None);
            if let Some(l) = &mut me.links {
                l.passengers.clear();
                l.leash_holder = None;
            }
            me.tidy_links();
            self.map.insert(me.id, me);
        }
    }

    #[inline]
    pub(crate) fn event(&mut self, e: Event) {
        if self.config.events {
            self.events.push(e);
        }
    }

    /// Queues [`Event::Collected`] and [`Event::PickedUp`] for a tracked `collected` (before the
    /// packet changes it): `amount` as sent, `item` the stack the client held, `removed` what
    /// the packet does to the entity.
    pub(crate) fn picked_up(
        &mut self,
        collected: i32,
        collector: i32,
        amount: Option<i32>,
        item: Option<(i32, i32)>,
        removed: bool,
    ) {
        if !self.config.events {
            return;
        }
        let Some(e) = self.map.get(&collected) else {
            return;
        };
        let (ty, class) = (e.ty, e.class());
        let by_self = Some(collector) == self.self_id || !self.map.contains_key(&collector);
        self.events.push(Event::Collected {
            collected,
            collector,
        });
        self.events.push(Event::PickedUp(Pickup {
            collected,
            collector,
            by_self,
            ty,
            class,
            amount,
            item,
            removed,
        }));
    }

    pub(crate) fn set_self(&mut self, id: i32) {
        if let Some(old) = self.self_id
            && self.map.remove(&old).is_some_and(|e| e.rides())
        {
            self.riders = self.riders.saturating_sub(1);
        }
        self.self_id = Some(id);
        let mut me = Entity::new(id, EntityType::Player);
        self.resolve(&mut me);
        self.map.insert(id, me);
    }

    /// Stamps the protocol family and resolves the vanilla size entry.
    fn resolve(&self, e: &mut Entity) {
        use crate::entity::Era;
        e.era = self.era;
        e.sizer = match self.era {
            #[cfg(feature = "v1_8")]
            Era::V1_8 => crate::v1_8::vanilla_size(e),
            #[cfg(feature = "v1_12")]
            Era::V1_12 => crate::v1_12::vanilla_size(e),
            #[cfg(feature = "v1_16_5")]
            Era::V1_16 => crate::v1_16_5::vanilla_size(e),
            #[cfg(feature = "v26_1")]
            Era::V26 => crate::v26_1::vanilla_size(e),
            #[cfg(feature = "v26_2")]
            Era::V26_2 => crate::v26_2::vanilla_size(e),
            #[cfg(feature = "v26_3")]
            Era::V26_3 => crate::v26_3::vanilla_size(e),
            #[cfg(feature = "v26_4")]
            Era::V26_4 => crate::v26_4::vanilla_size(e),
            #[allow(unreachable_patterns)]
            _ => None,
        };
    }

    /// Sets the clock that stamps [`Entity::position_tick`], [`Entity::spawn_tick`] and
    /// [`Entity::last_hurt_tick`] (the ghast client sets it to the tick in which the behaviour
    /// first sees the packets that follow).
    pub fn set_tick(&mut self, now: u64) {
        self.now = now;
    }

    /// The clock set with [`Entities::set_tick`].
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.now
    }

    /// Attaches the client view's state to a spawning entity (living entities, with the view on).
    #[inline]
    fn attach_client(&mut self, e: &mut Entity) {
        use crate::drawn::{Client, Lerp, legacy_lerp};
        use crate::entity::Era;
        let lerp = match e.era {
            Era::V1_8 | Era::V1_12 => legacy_lerp(e),
            _ if e.living => Some(Lerp::External),
            // 1.16.5 boats (registry id 6), armor stands (1, living, spawned as objects) and
            // minecarts interpolate in the client view.
            Era::V1_16
                if matches!(e.ty, EntityType::Registry(6 | 1))
                    || e.sizer.is_some_and(|s| s.name.ends_with("minecart")) =>
            {
                Some(Lerp::External)
            }
            _ => None,
        };
        if let Some(l) = lerp {
            self.order_seq = self.order_seq.wrapping_add(1);
            let c = Client::new(e, l, self.now, self.order_seq);
            // A 1.12 shulker starts busy (its first tick turns it).
            self.lerping += u32::from(c.busy());
            e.client = Some(Box::new(c));
        }
    }

    /// Turns the client view on or off for every tracked entity (on: drawn where the server has
    /// them now).
    pub(crate) fn set_client_motion(&mut self, on: bool) {
        if on == self.client_motion {
            return;
        }
        self.client_motion = on;
        self.lerping = 0;
        // Off: nothing ticks the pending resizes any more.
        #[cfg(feature = "v1_8")]
        if !self.resize_pending.is_empty() {
            crate::v1_8::apply_resizes(self);
        }
        let mut map = std::mem::take(&mut self.map);
        for e in map.values_mut() {
            if on && Some(e.id) != self.self_id {
                self.attach_client(e);
            } else {
                e.client = None;
            }
        }
        self.map = map;
    }

    /// One client tick of the legacy (1.8 / 1.12) drawn positions.
    pub(crate) fn step_drawn(&mut self) {
        #[cfg(feature = "v1_8")]
        if !self.resize_pending.is_empty() {
            crate::v1_8::apply_resizes(self);
        }
        if self.lerping == 0 {
            return;
        }
        let mut ended = 0;
        let mut moved = std::mem::take(&mut self.order_scratch);
        let pig_riders = if self.riders != 0 {
            self.pig_riders()
        } else {
            Vec::new()
        };
        for e in self.map.values_mut() {
            let on_ground = e.on_ground;
            if let Some(c) = e.client.as_deref_mut()
                && c.busy()
            {
                ended += u32::from(c.step(on_ground));
                // World.checkChunk after the entity's tick: another section's list takes it.
                let sec = crate::drawn::section_of(c.pos);
                if sec != c.section {
                    moved.push((c.spawn_seq, e.id, sec));
                }
            }
        }
        self.lerping -= ended;
        if self.riders != 0
            && matches!(
                self.era,
                crate::entity::Era::V1_8 | crate::entity::Era::V1_12
            )
        {
            for (id, rot) in pig_riders {
                if let Some(c) = self.map.get_mut(&id).and_then(|e| e.client.as_deref_mut()) {
                    c.rot = rot;
                }
            }
            self.seat_riders(&mut moved);
        }
        if !moved.is_empty() {
            self.resection(&mut moved);
        }
        self.order_scratch = moved;
    }

    /// 1.8 / 1.12 `PlayerEntity.tickRiding`: a player riding a pig keeps the rotation it had
    /// before its tick. The players on pigs and their drawn rotations before this tick.
    #[cold]
    #[inline(never)]
    fn pig_riders(&self) -> Vec<(i32, [f32; 2])> {
        if !matches!(
            self.era,
            crate::entity::Era::V1_8 | crate::entity::Era::V1_12
        ) {
            return Vec::new();
        }
        self.map
            .values()
            .filter(|e| {
                e.is_player()
                    && e.vehicle()
                        .and_then(|v| self.map.get(&v))
                        .is_some_and(|v| v.ty == EntityType::LegacyMob(90))
            })
            .filter_map(|e| e.client.as_deref().map(|c| (e.id, c.rot)))
            .collect()
    }

    /// 1.8 `tickRiding`: after its vehicle's tick a rider sits where the vehicle's
    /// `updatePassengerPosition` puts it, then its own chunk check follows its vehicle's.
    #[cold]
    #[inline(never)]
    fn seat_riders(&mut self, moved: &mut Vec<(u32, i32, [i32; 3])>) {
        // A vehicle is seated before its riders (`tickRiding` runs down the chain from the
        // root): by depth below the root.
        let mut riders: Vec<(u8, i32, i32)> = self
            .map
            .values()
            .filter_map(|e| {
                let v = e.vehicle()?;
                let mut depth = 0u8;
                let mut up = self.map.get(&v).and_then(Entity::vehicle);
                while let Some(u) = up
                    && depth < 16
                {
                    depth += 1;
                    up = self.map.get(&u).and_then(Entity::vehicle);
                }
                Some((depth, e.id, v))
            })
            .collect();
        riders.sort_unstable_by_key(|r| r.0);
        for (_, rid, vid) in riders {
            let Some(v) = self.map.get(&vid) else {
                continue;
            };
            let Some(vc) = v.client.as_deref() else {
                continue;
            };
            let Some(r) = self.map.get(&rid) else {
                continue;
            };
            let seat = if self.era == crate::entity::Era::V1_8 {
                crate::drawn::seat_1_8(v, vc, r).map(|p| (p, None))
            } else {
                crate::drawn::seat_1_12(v, vc, r)
            };
            let Some((seat, yaw)) = seat else {
                continue;
            };
            let vseq = vc.spawn_seq;
            if let Some(rc) = self.map.get_mut(&rid).and_then(|e| e.client.as_deref_mut()) {
                rc.pos = seat;
                rc.bb = None;
                if let Some(y) = yaw {
                    rc.rot[0] = y;
                }
                let sec = crate::drawn::section_of(seat);
                if sec != rc.section {
                    // The rider's check runs right after its vehicle's.
                    moved.retain(|m| m.1 != rid);
                    moved.push((vseq, rid, sec));
                }
            }
        }
    }

    /// The entities that changed sections in this tick join their new lists in the world's
    /// tick order (spawn order).
    #[cold]
    #[inline(never)]
    fn resection(&mut self, moved: &mut Vec<(u32, i32, [i32; 3])>) {
        // Spawn order; a rider (keyed by its vehicle's) after its vehicle.
        let riders: Vec<i32> = moved
            .iter()
            .filter(|m| self.map.get(&m.1).is_some_and(Entity::rides))
            .map(|m| m.1)
            .collect();
        moved.sort_by_key(|m| (m.0, riders.contains(&m.1)));
        for &(_, id, sec) in moved.iter() {
            self.order_seq = self.order_seq.wrapping_add(1);
            if let Some(c) = self.map.get_mut(&id).and_then(|e| e.client.as_deref_mut()) {
                c.section = sec;
                c.seq = self.order_seq;
            }
        }
        moved.clear();
    }

    /// The count of interpolating entities changed by `d` ([`crate::drawn::relative`] /
    /// `teleport`).
    #[inline]
    pub(crate) fn lerp_changed(&mut self, d: i32) {
        self.lerping = self.lerping.wrapping_add_signed(d);
    }

    /// An entity left the store: it no longer counts as interpolating.
    #[inline]
    fn forget_lerp(&mut self, e: &Entity) {
        if e.client.as_ref().is_some_and(|c| c.busy()) {
            self.lerping -= 1;
        }
    }

    /// 1.8.9 / 1.12.2: a moving piston moved entity `id` on the client (`Entity.move`): the
    /// client view draws it at `pos` with box `bb` (`[min_x, min_y, min_z, max_x, max_y,
    /// max_z]`) until its next interpolation step, and keeps its ground and web state. `false`
    /// when the client view does not keep the entity.
    pub(crate) fn legacy_pushed(
        &mut self,
        id: i32,
        pos: [f64; 3],
        bb: [f64; 6],
        on_ground: bool,
        in_web: bool,
    ) -> bool {
        let Some(e) = self.map.get_mut(&id) else {
            return false;
        };
        let Some(c) = e.client.as_deref_mut() else {
            return false;
        };
        // A 1.12 shulker on its attached block.
        let attached = c.shulker.as_ref().is_some_and(|s| s.attached.is_some());
        if c.lerp == crate::drawn::Lerp::External {
            return false;
        }
        let d = c.legacy_pushed(pos, bb, on_ground, in_web, attached);
        self.lerp_changed(d);
        true
    }

    /// The client's own tick of entity `id` put it in a cobweb (`isInWeb` of its client copy).
    pub(crate) fn legacy_in_web(&mut self, id: i32) -> bool {
        match self.map.get_mut(&id).and_then(|e| e.client.as_deref_mut()) {
            Some(c) if c.lerp != crate::drawn::Lerp::External => {
                c.in_web = true;
                true
            }
            _ => false,
        }
    }

    /// The client's own hit on entity `id` pushed it (`Entity.addVelocity` after an attack the
    /// client counts as landed): a 1.8 boat drifts by it in the client view.
    pub(crate) fn knock(&mut self, id: i32, d: [f64; 3]) {
        if let Some(c) = self.map.get_mut(&id).and_then(|e| e.client.as_deref_mut()) {
            let x = c.add_velocity(d);
            self.lerp_changed(x);
        }
    }

    /// A hurt (status or damage event) of entity `id`: stamps it and queues [`Event::Hurt`].
    #[inline]
    pub(crate) fn hurt(&mut self, id: i32, attacker: Option<i32>) {
        let now = self.now;
        if let Some(c) = self.map.get_mut(&id).and_then(|e| e.client.as_deref_mut()) {
            c.hurt = Some(now);
        }
        self.event(Event::Hurt { id, attacker });
    }

    /// Adds an entity, replacing (and unlinking) any entity with the same id, as vanilla does.
    pub(crate) fn spawn(&mut self, mut e: Entity) {
        let id = e.id;
        self.resolve(&mut e);
        if Some(id) == self.self_id {
            return;
        }
        if self.client_motion {
            self.attach_client(&mut e);
        }
        if self.map.contains_key(&id) {
            self.unlink(id);
        }
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if !self.stepped.is_empty() {
            self.stepped.remove(&id);
        }
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if !self.sleeping.is_empty() {
            self.sleeping.remove(&id);
        }
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if !self.motions.is_empty() {
            self.motions.remove(&id);
        }
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if !self.camel_pose.is_empty() {
            self.camel_pose.remove(&id);
        }
        let cap = self.map.capacity();
        if let Some(old) = self.map.insert(id, e) {
            self.forget_lerp(&old);
        }
        after_insert(&mut self.map, cap);
        self.event(Event::Spawned(id));
    }

    pub(crate) fn remove(&mut self, id: i32) -> bool {
        if Some(id) == self.self_id || !self.map.contains_key(&id) {
            return false;
        }
        self.unlink(id);
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if !self.stepped.is_empty() {
            self.stepped.remove(&id);
        }
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if !self.sleeping.is_empty() {
            self.sleeping.remove(&id);
        }
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if !self.motions.is_empty() {
            self.motions.remove(&id);
        }
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        if !self.camel_pose.is_empty() {
            self.camel_pose.remove(&id);
        }
        if let Some(e) = self.map.remove(&id) {
            self.forget_lerp(&e);
            self.event(Event::Removed { id, ty: e.ty });
        }
        shrink_map(&mut self.map);
        true
    }

    /// Detaches `id` from its vehicle, passengers and leash links.
    fn unlink(&mut self, id: i32) {
        let Some(e) = self.map.get_mut(&id) else {
            return;
        };
        if e.links.is_none() && !e.rides() && !self.any_leash {
            return;
        }
        let vehicle = e.take_vehicle();
        let passengers = e.take_passengers();
        if let Some(v) = vehicle {
            self.riders = self.riders.saturating_sub(1);
            if let Some(v) = self.map.get_mut(&v) {
                v.remove_passenger(id);
            }
        }
        for p in passengers {
            if let Some(p) = self.map.get_mut(&p)
                && p.vehicle() == Some(id)
            {
                let id = p.id;
                p.set_vehicle(None);
                self.riders = self.riders.saturating_sub(1);
                self.event(Event::Mounted { id, vehicle: None });
            }
        }
        if self.any_leash {
            for other in self.map.values_mut() {
                if other.leash_holder() == Some(id) {
                    other.set_leash_holder(None);
                }
            }
        }
    }

    /// `startRiding` in the client view: a 1.8 dismount puts a rider that is not living on top
    /// of its old vehicle (`Entity.startRiding(null)`: `refreshPositionAndAngles(x, minY +
    /// height, z)` with the vehicle's current height; `LivingEntity.startRiding(null)` moves
    /// nothing on the client); a mount seats it at the next tick (`updatePassengerPosition`).
    #[cold]
    #[inline(never)]
    fn seat_change(&mut self, rider: i32, old: Option<i32>, vehicle: Option<i32>) {
        // 1.8 types that are not living: the objects other than the armor stand.
        let not_living = || {
            self.map.get(&rider).is_some_and(
                |r| matches!(r.entity_type(), crate::EntityType::LegacyObject(t) if t != 78),
            )
        };
        let top = match (vehicle, old.and_then(|o| self.map.get(&o))) {
            // 1.12's client moves nothing at a dismount.
            (None, Some(o)) if self.era == crate::entity::Era::V1_8 && not_living() => {
                o.client.as_deref().and_then(|c| {
                    let h = o.dimensions()?.height;
                    Some([c.pos[0], c.pos[1] + f64::from(h), c.pos[2]])
                })
            }
            _ => None,
        };
        let Some(c) = self
            .map
            .get_mut(&rider)
            .and_then(|e| e.client.as_deref_mut())
        else {
            return;
        };
        let idle = !c.busy();
        if let Some(p) = top {
            c.pos = p;
            c.bb = None;
        }
        c.order_pending = true;
        let d = i32::from(c.busy()) - i32::from(!idle);
        self.lerp_changed(d);
    }

    /// `true` when `vehicle` is `rider` or (indirectly) rides `rider`.
    fn rides(&self, vehicle: i32, rider: i32) -> bool {
        let mut cur = Some(vehicle);
        let mut guard = 0;
        while let Some(c) = cur {
            if c == rider {
                return true;
            }
            guard += 1;
            if guard > 64 {
                return true;
            }
            cur = self.map.get(&c).and_then(Entity::vehicle);
        }
        false
    }

    /// Makes `rider` ride `vehicle` (or dismount with `None`). `single` = 1.8 semantics (one
    /// rider per vehicle: a previous rider is dismounted). Returns `false` when ignored.
    pub(crate) fn mount(&mut self, rider: i32, vehicle: Option<i32>, single: bool) -> bool {
        if !self.map.contains_key(&rider) {
            return false;
        }
        if let Some(v) = vehicle
            && (!self.map.contains_key(&v) || self.rides(v, rider))
        {
            return false;
        }
        // Leave the old vehicle.
        let old = self.map.get_mut(&rider).and_then(Entity::take_vehicle);
        if let Some(o) = old {
            self.riders = self.riders.saturating_sub(1);
            if let Some(o) = self.map.get_mut(&o) {
                o.remove_passenger(rider);
            }
        }
        if self.client_motion
            && matches!(
                self.era,
                crate::entity::Era::V1_8 | crate::entity::Era::V1_12
            )
        {
            self.seat_change(rider, old, vehicle);
        }
        if let Some(v) = vehicle {
            let prev: Vec<i32> = if single {
                self.map
                    .get_mut(&v)
                    .map(Entity::take_passengers)
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            for p in prev {
                if let Some(p) = self.map.get_mut(&p)
                    && p.rides()
                {
                    let id = p.id;
                    p.set_vehicle(None);
                    self.riders = self.riders.saturating_sub(1);
                    self.event(Event::Mounted { id, vehicle: None });
                }
            }
            if let Some(ve) = self.map.get_mut(&v) {
                ve.push_passenger(rider);
            }
            if let Some(r) = self.map.get_mut(&rider) {
                r.set_vehicle(Some(v));
                self.riders += 1;
            }
        }
        if old != vehicle {
            self.event(Event::Mounted { id: rider, vehicle });
        }
        true
    }

    /// 1.16 `set_passengers`: ejects every current passenger of `vehicle`, then mounts `ids`.
    pub(crate) fn set_passengers(&mut self, vehicle: i32, ids: impl Iterator<Item = i32>) -> bool {
        let Some(v) = self.map.get_mut(&vehicle) else {
            return false;
        };
        let old = v.take_passengers();
        let first = self.events.len();
        for p in &old {
            if let Some(p) = self.map.get_mut(p)
                && p.vehicle() == Some(vehicle)
            {
                let id = p.id;
                p.set_vehicle(None);
                self.riders = self.riders.saturating_sub(1);
                self.event(Event::Mounted { id, vehicle: None });
            }
        }
        // Reuse the old buffer for the new list (no allocation in steady state).
        let mut old = old;
        old.clear();
        if let Some(v) = self.map.get_mut(&vehicle) {
            v.set_passengers(old);
        }
        for id in ids {
            let left = Event::Mounted { id, vehicle: None };
            let left = self.events[first..].iter().position(|e| *e == left);
            if self.mount(id, Some(vehicle), false)
                && let Some(i) = left
            {
                // It only stayed: neither got off nor on.
                self.events.pop();
                self.events.remove(first + i);
            }
        }
        true
    }

    pub(crate) fn leash(&mut self, id: i32, holder: Option<i32>) -> bool {
        match self.map.get_mut(&id) {
            Some(e) => {
                e.set_leash_holder(holder);
                self.any_leash |= holder.is_some();
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Entities {
        let mut s = Entities::new(Config {
            events: true,
            ..Config::default()
        });
        for id in 1..=4 {
            s.spawn(Entity::new(id, EntityType::Registry(6)));
        }
        s
    }

    /// Bytes per tracked entity (the map slot adds the 4-byte key, padded).
    #[test]
    fn entity_size() {
        let n = std::mem::size_of::<Entity>();
        eprintln!("size_of::<Entity>() = {n}");
        // 0.3.0 – 0.4.3: 232 bytes. Riding, leash and effects sit behind one pointer, the
        // metadata is an exact-size block (pointer + length); the 26.x state is boxed.
        // 0.4.8: + 8 bytes, the pointer to the client view's drawn state and clocks.
        let modern = cfg!(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ));
        assert!(n <= if modern { 176 } else { 168 }, "{n}");
        #[cfg(any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        ))]
        {
            let b = std::mem::size_of::<crate::modern_state::State>();
            eprintln!("size_of::<modern_state::State>() = {b} (heap, 26.x entities only)");
            // 0.6.2: + 8 bytes, `yHeadRotO` / `xRotO` (horse-family boarding snap).
            assert!(b <= 128, "{b}");
        }
    }

    #[test]
    fn mount_single_and_multi() {
        let mut s = store();
        assert!(s.mount(1, Some(2), true));
        assert!(s.mount(3, Some(2), true)); // 1.8: replaces rider 1
        assert_eq!(s.get(2).unwrap().passengers(), &[3]);
        assert_eq!(s.get(1).unwrap().vehicle(), None);
        assert!(!s.mount(2, Some(3), true), "cycle");
        assert!(s.set_passengers(4, [1, 3].into_iter()));
        assert_eq!(s.get(4).unwrap().passengers(), &[1, 3]);
        assert_eq!(s.get(2).unwrap().passengers(), &[] as &[i32]);
        assert_eq!(s.get(3).unwrap().vehicle(), Some(4));
        s.remove(4);
        assert_eq!(s.get(1).unwrap().vehicle(), None);
        assert_eq!(s.get(3).unwrap().vehicle(), None);
    }

    #[test]
    fn self_entry_survives_clear() {
        let mut s = store();
        s.set_self(9);
        s.spawn(Entity::new(9, EntityType::Registry(1))); // ignored: own id
        assert_eq!(s.get(9).unwrap().entity_type(), EntityType::Player);
        assert!(!s.remove(9));
        assert!(s.set_passengers(4, [9].into_iter()));
        s.drain_events().for_each(drop);
        s.clear();
        let off = Event::Mounted {
            id: 9,
            vehicle: None,
        };
        assert_eq!(s.events.remove(0), off);
        assert_eq!(s.len(), 1);
        assert!(s.me().is_some());
        assert_eq!(s.drain_events().count(), 4);
        assert_eq!(s.iter().count(), 0);
    }
}
