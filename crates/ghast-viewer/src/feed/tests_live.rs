//! Entities, the bot and its panels in revision 2, on every version, with a page that folds the
//! messages as `web/src/shared/protocol2.ts` says.

use std::collections::BTreeMap;

use ghast_client::Vec3;
use ghast_entity::Config;
use ghast_inventory::{Version as Inv, WindowKind};
use ghast_protocol::nbt::{Compound, List, NamedTag, RawNbt, Tag};
use serde_json::{Value, json};

use super::*;
use crate::limits;
use crate::protocol::{Reader, SELF, eflag, messages};
use crate::protocol2::Spawn;

/// What a page holds of everything but the blocks.
#[derive(Debug, Clone, Default, PartialEq)]
struct Page {
    spawns: BTreeMap<u32, Spawn>,
    meta: BTreeMap<u32, Value>,
    worn: BTreeMap<u32, Value>,
    estate: BTreeMap<u32, (u8, u32)>,
    skins: BTreeMap<u32, Vec<u8>>,
    /// The patched panels.
    panels: BTreeMap<u8, Value>,
    /// Messages that replace each other.
    last: BTreeMap<u8, Vec<u8>>,
    chat: Vec<Value>,
}

impl Page {
    fn play(&mut self, frame: &[u8]) {
        for m in messages(frame).map(Result::unwrap) {
            let mut r = Reader::new(m.body);
            match m.ty {
                p2::s::SPAWN2 => {
                    let spawn = Spawn::read(&mut r).unwrap();
                    self.meta.remove(&spawn.id);
                    self.worn.remove(&spawn.id);
                    self.estate.remove(&spawn.id);
                    self.spawns.insert(spawn.id, spawn);
                }
                p2::s::META => {
                    let (id, patch) = p2::read_entity_json(&mut r).unwrap();
                    assert!(id == SELF || self.spawns.contains_key(&id), "META of {id}");
                    p2::merge(self.meta.entry(id).or_default(), patch, &[]);
                }
                p2::s::EQUIP2 => {
                    let (id, worn) = p2::read_entity_json(&mut r).unwrap();
                    assert!(
                        id == SELF || self.spawns.contains_key(&id),
                        "EQUIP2 of {id}"
                    );
                    self.worn.insert(id, worn);
                }
                s::ESTATE => {
                    for _ in 0..r.u16().unwrap() {
                        let id = r.u32().unwrap();
                        let state = (r.u8().unwrap(), r.u32().unwrap());
                        self.estate.insert(id, state);
                    }
                }
                s::REMOVE => {
                    for _ in 0..r.u16().unwrap() {
                        let id = r.u32().unwrap();
                        self.spawns.remove(&id);
                        self.meta.remove(&id);
                        self.worn.remove(&id);
                        self.estate.remove(&id);
                        self.skins.remove(&id);
                    }
                }
                s::SKIN => {
                    self.skins.insert(r.u32().unwrap(), m.body.to_vec());
                }
                p2::s::CHAT => {
                    p2::merge_chat(&mut self.chat, serde_json::from_slice(m.body).unwrap());
                }
                ty if p2::tables(ty).is_some() => {
                    let patch = serde_json::from_slice(m.body).unwrap();
                    let state = self.panels.entry(ty).or_default();
                    p2::merge(state, patch, p2::tables(ty).unwrap());
                }
                p2::s::STATUS | p2::s::TITLE | p2::s::ACTIONBAR => {
                    self.last.insert(m.ty, m.body.to_vec());
                }
                s::RESET => {
                    self.spawns.clear();
                    self.meta.retain(|&id, _| id == SELF);
                    self.worn.retain(|&id, _| id == SELF);
                    self.estate.retain(|&id, _| id == SELF);
                    self.skins.retain(|&id, _| id == SELF);
                    self.panels.remove(&p2::s::DRAW);
                    self.last.remove(&p2::s::BORDER);
                }
                p2::s::BORDER if m.body == b"null" => {
                    self.last.remove(&m.ty);
                }
                p2::s::BORDER => {
                    self.last.insert(m.ty, m.body.to_vec());
                }
                _ => {}
            }
        }
        if (self.panels.get(&p2::s::DRAW)).is_some_and(|d| d["layers"] == json!({})) {
            self.panels.remove(&p2::s::DRAW);
        }
        // (a mob without clothes has no message, an undressed one an empty one)
        self.worn.retain(|&id, w| id == SELF || w != &json!({}));
        self.meta.retain(|&id, m| id == SELF || m != &json!({}));
        self.estate.retain(|&id, e| id == SELF || *e != (0, 0));
    }

    fn tick(&mut self, f: &TickFrames) {
        for part in parts(f) {
            self.play(part);
        }
    }

    /// What a page gets that comes now.
    fn late(feed: &mut Feed) -> Page {
        let mut page = Page::default();
        page.play(&feed.snapshot());
        page
    }
}

/// A tracker of some version, fed with packets.
trait Track {
    fn apply(&mut self, id: i32, body: Vec<u8>);
    fn entities(&self) -> &Entities;
}

macro_rules! track {
    ($($(#[$on:meta])? $v:ident),*) => {$(
        $(#[$on])?
        impl Track for ghast_entity::$v::Tracker {
            fn apply(&mut self, id: i32, body: Vec<u8>) {
                self.apply_body(id, &body.into()).unwrap();
            }
            fn entities(&self) -> &Entities {
                self
            }
        }
    )*};
}
track!(
    v1_8,
    v1_12,
    v1_16_5,
    #[cfg(feature = "v26_1")]
    v26_1,
    #[cfg(feature = "v26_2")]
    v26_2,
    #[cfg(feature = "v26_3")]
    v26_3,
    #[cfg(feature = "v26_4")]
    v26_4
);

/// The packets the tests send, by the numbers of a version.
struct Wire {
    player: i32,
    object: i32,
    equipment: i32,
    attach: i32,
    passengers: i32,
    remove: i32,
    metadata: i32,
    animation: i32,
    world_event: i32,
}

macro_rules! wire {
    ($v:ident, $player:ident, $passengers:ident) => {{
        use ghast_protocol::$v::play::clientbound::id;
        Wire {
            player: id::$player,
            object: id::SPAWN_ENTITY,
            equipment: id::ENTITY_EQUIPMENT,
            attach: id::ATTACH_ENTITY,
            passengers: id::$passengers,
            remove: id::ENTITY_DESTROY,
            metadata: id::ENTITY_METADATA,
            animation: id::ANIMATION,
            world_event: id::WORLD_EVENT,
        }
    }};
}

fn varint(b: &mut Vec<u8>, v: i32) {
    let mut v = v as u32;
    while v >= 0x80 {
        b.push(v as u8 | 0x80);
        v >>= 7;
    }
    b.push(v as u8);
}

/// A bot among entities, with things.
struct Player {
    game: GameVersion,
    tracker: Box<dyn Track>,
    wire: Wire,
    inventory: Inventory,
    tick: u64,
    gliding: bool,
    bed: Option<[i32; 3]>,
    joined: bool,
    chat: Vec<ghast_client::ChatMessage>,
    /// Has the border and is the clock it moves by.
    world: ghast_world::v1_8::World,
}

/// The versions of this build.
fn versions() -> Vec<GameVersion> {
    [
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
        GameVersion::V26_1,
        GameVersion::V26_2,
        GameVersion::V26_3,
        GameVersion::V26_4_1,
    ]
    .into_iter()
    .filter(|&v| crate::version::of(v).is_some())
    .collect()
}

/// 1.8.9 and 1.12.2: blocks and items with a metadata value.
fn legacy(game: GameVersion) -> bool {
    matches!(game, GameVersion::V1_8_9 | GameVersion::V1_12_2)
}

/// 26.x: items with components.
fn modern(game: GameVersion) -> bool {
    !legacy(game) && game != GameVersion::V1_16_5
}

/// The number of an item.
fn item(game: GameVersion, name: &str) -> i32 {
    let v = crate::version::of(game).unwrap().items;
    (1..3000)
        .find(|&i| Stack::new(i, 1, 0).item_name(v) == Some(name))
        .unwrap_or_else(|| panic!("{game:?} {name}"))
}

impl Player {
    fn new(game: GameVersion) -> Self {
        // (26.x wants a player in the tab list first)
        let mut config = Config::default();
        config.player_list = !modern(game);
        macro_rules! with {
            ($v:ident, $p:ident, $player:ident, $passengers:ident) => {
                (
                    Box::new(ghast_entity::$v::Tracker::new(config)) as Box<dyn Track>,
                    wire!($p, $player, $passengers),
                )
            };
        }
        let (tracker, wire) = match game {
            GameVersion::V1_8_9 => with!(v1_8, v1_8, NAMED_ENTITY_SPAWN, ATTACH_ENTITY),
            GameVersion::V1_12_2 => with!(v1_12, v1_12_2, NAMED_ENTITY_SPAWN, SET_PASSENGERS),
            GameVersion::V1_16_5 => with!(v1_16_5, v1_16_5, NAMED_ENTITY_SPAWN, SET_PASSENGERS),
            #[cfg(feature = "v26_1")]
            GameVersion::V26_1 => with!(v26_1, v26_1, SPAWN_ENTITY, SET_PASSENGERS),
            #[cfg(feature = "v26_2")]
            GameVersion::V26_2 => with!(v26_2, v26_2, SPAWN_ENTITY, SET_PASSENGERS),
            #[cfg(feature = "v26_3")]
            GameVersion::V26_3 => with!(v26_3, v26_3, SPAWN_ENTITY, SET_PASSENGERS),
            #[cfg(feature = "v26_4")]
            GameVersion::V26_4_1 => with!(v26_4, v26_4, SPAWN_ENTITY, SET_PASSENGERS),
            other => panic!("{other:?}"),
        };
        Player {
            game,
            tracker,
            wire,
            inventory: Inventory::new(crate::version::of(game).unwrap().items).unwrap(),
            tick: 0,
            gliding: false,
            bed: None,
            joined: false,
            chat: Vec::new(),
            world: ghast_world::v1_8::World::new(ghast_world::WorldConfig::default()),
        }
    }

    fn inv(&self) -> Inv {
        self.inventory.version()
    }

    /// Another player appears.
    fn spawn_player(&mut self, id: i32) {
        let mut b = Vec::new();
        varint(&mut b, id);
        b.extend([id as u8; 16]);
        match self.inv() {
            // position in 1/32, angles, held item, no metadata
            Inv::V1_8 => {
                b.extend([0; 12]);
                b.extend([0, 0, 0, 0, 0x7f]);
            }
            Inv::V1_12 => {
                b.extend([0; 26]);
                b.push(0xff);
            }
            Inv::V1_16_5 => b.extend([0; 26]),
            _ => {
                let ty = (0..400)
                    .find(|&i| self.type_name(i) == Some("player"))
                    .unwrap();
                varint(&mut b, ty);
                b.extend([0; 24 + 5]);
            }
        }
        self.tracker.apply(self.wire.player, b);
    }

    fn type_name(&self, id: i32) -> Option<&'static str> {
        let ty = ghast_entity::EntityType::Registry(id as u16);
        let info = (crate::version::of(self.game).unwrap().entity)(ty)?;
        Some(info.name)
    }

    /// A thing appears: `old` its number to 1.12.2, `name` later.
    fn spawn_object(&mut self, id: i32, old: u8, name: &str, data: i32) {
        let mut b = Vec::new();
        varint(&mut b, id);
        match self.inv() {
            Inv::V1_8 => {
                b.push(old);
                b.extend([0; 14]);
                b.extend(data.to_be_bytes());
                b.extend(if data > 0 { &[0; 6][..] } else { &[] });
            }
            Inv::V1_12 => {
                b.extend([id as u8; 16]);
                b.push(old);
                b.extend([0; 26]);
                b.extend(data.to_be_bytes());
                b.extend([0; 6]);
            }
            v => {
                b.extend([id as u8; 16]);
                let ty = (0..400).find(|&i| self.type_name(i) == Some(name)).unwrap();
                varint(&mut b, ty);
                b.extend([0; 24]);
                if v == Inv::V1_16_5 {
                    b.extend([0; 2]);
                    b.extend(data.to_be_bytes());
                    b.extend([0; 6]);
                } else {
                    b.extend([0; 4]);
                    varint(&mut b, data);
                }
            }
        }
        self.tracker.apply(self.wire.object, b);
    }

    fn equip(&mut self, id: i32, slot: u8, name: &str) {
        let item = item(self.game, name);
        let mut b = Vec::new();
        varint(&mut b, id);
        match self.inv() {
            Inv::V1_8 | Inv::V1_12 => {
                if self.inv() == Inv::V1_8 {
                    b.push(0);
                }
                b.push(slot);
                b.extend((item as i16).to_be_bytes());
                b.extend([1, 0, 0, 0]);
            }
            Inv::V1_16_5 => {
                b.extend([slot, 1]);
                varint(&mut b, item);
                b.extend([1, 0]);
            }
            _ => {
                b.extend([slot, 1]);
                varint(&mut b, item);
                b.extend([0, 0]);
            }
        }
        self.tracker.apply(self.wire.equipment, b);
    }

    /// `rider` sits on `on` (behind `first`).
    fn ride(&mut self, on: i32, riders: &[i32]) {
        let mut b = Vec::new();
        if self.inv() == Inv::V1_8 {
            b.extend(riders[0].to_be_bytes());
            b.extend(on.to_be_bytes());
            b.push(0);
        } else {
            varint(&mut b, on);
            varint(&mut b, riders.len() as i32);
            riders.iter().for_each(|&r| varint(&mut b, r));
        }
        self.tracker.apply(self.wire.passengers, b);
    }

    fn leash(&mut self, id: i32, holder: i32) {
        let mut b = Vec::new();
        b.extend(id.to_be_bytes());
        b.extend(holder.to_be_bytes());
        if self.inv() == Inv::V1_8 {
            b.push(1);
        }
        self.tracker.apply(self.wire.attach, b);
    }

    /// One value of its metadata, of the version's type `ty`.
    fn metadata(&mut self, id: i32, index: u8, ty: u8, value: &[u8]) {
        let mut b = Vec::new();
        varint(&mut b, id);
        if self.inv() == Inv::V1_8 {
            b.push(ty << 5 | index);
            b.extend(value);
            b.push(0x7f);
        } else {
            b.extend([index, ty]);
            b.extend(value);
            b.push(0xff);
        }
        self.tracker.apply(self.wire.metadata, b);
    }

    /// The first byte of its metadata.
    fn flags(&mut self, id: i32, flags: u8) {
        self.metadata(id, 0, 0, &[flags]);
    }

    fn remove(&mut self, id: i32) {
        let mut b = vec![1];
        varint(&mut b, id);
        self.tracker.apply(self.wire.remove, b);
    }

    /// Something in slot `n` of its own inventory (window 0).
    fn put(&mut self, n: i16, stack: Option<Stack>) {
        self.inventory.on_set_slot(0, n, stack);
    }
}

impl BotView for Player {
    fn tick(&self) -> u64 {
        self.tick
    }
    fn version(&self) -> GameVersion {
        self.game
    }
    fn pose(&self) -> Pose {
        Pose {
            pos: Vec3::new(0.5, 64.0, 0.5),
            ..Pose::default()
        }
    }
    fn entity_id(&self) -> i32 {
        1
    }
    fn health(&self) -> Health {
        Health::default()
    }
    fn held_slot(&self) -> u8 {
        self.inventory.selected()
    }
    fn hotbar(&self, k: usize) -> Option<&Stack> {
        self.inventory.hotbar(k)
    }
    fn armor(&self, a: usize) -> Option<&Stack> {
        self.inventory.armor(a)
    }
    fn mining(&self) -> Option<(BlockPos, f32)> {
        None
    }
    fn broken(&self) -> u64 {
        0
    }
    fn using_item(&self) -> bool {
        false
    }
    fn dimension(&self) -> &str {
        "minecraft:overworld"
    }
    fn is_column_loaded(&self, _: i32, _: i32) -> bool {
        false
    }
    fn raw_block(&self, _: i32, _: i32, _: i32) -> Option<u32> {
        None
    }
    fn entities(&self) -> Option<&Entities> {
        Some(self.tracker.entities())
    }
    fn block_updates(&self) -> &[(BlockPos, u32)] {
        &[]
    }
    fn raw(&self) -> &[RawInbound] {
        &[]
    }
    fn joined(&self) -> bool {
        self.joined
    }
    fn respawned(&self) -> bool {
        false
    }
    fn inventory(&self) -> Option<&Inventory> {
        Some(&self.inventory)
    }
    fn gliding(&self) -> bool {
        self.gliding
    }
    fn sleeping(&self) -> Option<[i32; 3]> {
        self.bed
    }
    fn border(&self) -> Option<&ghast_world::Border> {
        Some(self.world.border())
    }
    fn chat(&self) -> &[ghast_client::ChatMessage] {
        &self.chat
    }
}

fn feed() -> Feed {
    feed_with(Arc::new(SkinStore::new(Vec::new())))
}

fn feed_with(skins: Arc<SkinStore>) -> Feed {
    let cfg = FeedConfig {
        account: "Bot".into(),
        view_distance: 2,
        unbudgeted: true,
        chat: crate::ChatLog::default(),
    };
    Feed::new(cfg, skins, 2)
}

/// A page that watches from the beginning.
struct Watcher {
    feed: Feed,
    page: Page,
}

impl Watcher {
    fn new() -> Self {
        Watcher {
            feed: feed(),
            page: Page::default(),
        }
    }

    /// One tick; a page that comes after it knows the same.
    fn tick(&mut self, bot: &mut Player) -> TickFrames {
        bot.tick += 1;
        bot.world.advance_time(50);
        let f = self.feed.tick(bot);
        self.page.tick(&f);
        assert_eq!(
            Page::late(&mut self.feed),
            self.page,
            "{:?}: a late page",
            bot.game
        );
        f
    }
}

/// The parts of a tick for a page that wants everything.
fn parts(f: &TickFrames) -> impl Iterator<Item = &Bytes> {
    let all = [&f.reliable, &f.hud, &f.social, &f.volatile, &f.fx];
    all.into_iter().flatten()
}

fn count(f: &TickFrames, ty: u8) -> usize {
    of(f, ty).len()
}

fn of(f: &TickFrames, ty: u8) -> Vec<Vec<u8>> {
    (parts(f).flat_map(|b| messages(b)).map(Result::unwrap))
        .filter(|m| m.ty == ty)
        .map(|m| m.body.to_vec())
        .collect()
}

/// A dropped item and a name, by the game's own fields.
#[test]
fn metadata_goes_by_name() {
    for game in versions() {
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        bot.spawn_object(9, 2, "item", 1);
        bot.spawn_player(7);
        w.tick(&mut bot);
        assert!(!w.page.meta.contains_key(&9), "{game:?}: nothing known yet");
        let diamond = item(game, "diamond");
        // where and how the version has it: index, type, stack
        let (index, ty) = match bot.inv() {
            Inv::V1_8 => (10, 5),
            Inv::V1_12 => (6, 5),
            Inv::V1_16_5 => (7, 6),
            _ => (8, 7),
        };
        let stack = |count: u8| {
            let mut b = Vec::new();
            match game {
                _ if legacy(game) => {
                    b.extend((diamond as i16).to_be_bytes());
                    b.extend([count, 0, 0, 0]);
                }
                GameVersion::V1_16_5 => {
                    b.push(1);
                    varint(&mut b, diamond);
                    b.extend([count, 0]);
                }
                _ => {
                    b.push(count);
                    varint(&mut b, diamond);
                    b.extend([0, 0]);
                }
            }
            b
        };
        bot.metadata(9, index, ty, &stack(5));
        let f = w.tick(&mut bot);
        assert_eq!(count(&f, p2::s::META), 1, "{game:?}");
        let five = json!({"id": "minecraft:diamond", "count": 5});
        assert_eq!(w.page.meta[&9]["item"], five, "{game:?}");
        bot.metadata(9, index, ty, &stack(1));
        w.tick(&mut bot);
        let one = json!({"id": "minecraft:diamond"});
        assert_eq!(w.page.meta[&9]["item"], one, "{game:?}");

        // a name, and none again
        let (ty, name, none): (u8, Vec<u8>, &[u8]) = match bot.inv() {
            Inv::V1_8 => (4, b"\x05\xc2\xa7cBo".to_vec(), &[0]),
            Inv::V1_12 => (3, b"\x05\xc2\xa7cBo".to_vec(), &[0]),
            Inv::V1_16_5 => (5, b"\x01\x0d{\"text\":\"Bo\"}".to_vec(), &[0]),
            _ => (6, b"\x01\x08\x00\x02Bo".to_vec(), &[0]),
        };
        bot.metadata(7, 2, ty, &name);
        w.tick(&mut bot);
        let want = match bot.inv() {
            Inv::V1_8 | Inv::V1_12 => json!("§cBo"),
            Inv::V1_16_5 => json!({"text": "Bo"}),
            _ => json!("Bo"),
        };
        assert_eq!(w.page.meta[&7]["custom_name"], want, "{game:?}");
        bot.metadata(7, 2, ty, none);
        let f = w.tick(&mut bot);
        let gone = p2::read_entity_json(&mut Reader::new(&of(&f, p2::s::META)[0])).unwrap();
        assert_eq!(gone, (7, json!({"custom_name": null})), "{game:?}");
    }
}

/// The swirls around somebody under a potion, and the smoke of a furnace minecart.
#[test]
fn swirls_and_smoke() {
    for game in versions() {
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        bot.spawn_player(7);
        bot.spawn_object(9, 10, "furnace_minecart", 2);
        w.tick(&mut bot);
        for id in [7, 9] {
            assert!(!w.page.meta.contains_key(&id), "{game:?} {id}");
        }
        let green = 0x33_cc66i32;
        // where the version has them: (index, type) of the effects, of `ambient`, of the fuel
        let (effects, ambient, fuel) = match bot.inv() {
            Inv::V1_8 => ((7, 2), (8, 0), (16, 0)),
            Inv::V1_12 => ((8, 1), (9, 6), (12, 6)),
            Inv::V1_16_5 => ((9, 1), (10, 7), (13, 7)),
            _ => ((10, 17), (11, 8), (13, 8)),
        };
        let old = matches!(bot.inv(), Inv::V1_8 | Inv::V1_12 | Inv::V1_16_5);
        let mut b = Vec::new();
        if bot.inv() == Inv::V1_8 {
            b.extend(green.to_be_bytes());
        } else if old {
            varint(&mut b, green);
        } else {
            // two effects; the kind of particle by its number in the version
            let of = |kind: i32, n: u8| {
                let mut b = vec![n];
                for _ in 0..n {
                    varint(&mut b, kind);
                    b.extend((0xff00_0000u32 as i32 | green).to_be_bytes());
                }
                b
            };
            let named = |kind: &i32| {
                let list = crate::moments::swirls(bot.inv(), &of(*kind, 1).into());
                list.is_some_and(|l| l[0]["name"] == "entity_effect")
            };
            b = of((0..200).find(named).unwrap(), 2);
        }
        bot.metadata(7, effects.0, effects.1, &b);
        bot.metadata(7, ambient.0, ambient.1, &[1]);
        bot.metadata(9, fuel.0, fuel.1, &[1]);
        w.tick(&mut bot);
        let want = if old {
            json!({"effect_color": green, "effect_ambience": true})
        } else {
            let one = json!({"name": "entity_effect", "color": green});
            json!({"effect_particles": [one, one], "effect_ambience": true})
        };
        assert_eq!(w.page.meta[&7], want, "{game:?}");
        assert_eq!(w.page.meta[&9]["fuel"], true, "{game:?}");
        // over, and out
        if !old {
            bot.metadata(7, effects.0, effects.1, &[0]);
        }
        bot.metadata(7, ambient.0, ambient.1, &[0]);
        bot.metadata(9, fuel.0, fuel.1, &[0]);
        w.tick(&mut bot);
        for (id, key) in [(7, "effect_particles"), (7, "effect_ambience"), (9, "fuel")] {
            let held = w.page.meta.get(&id).and_then(|m| m.get(key));
            assert_eq!(held, None, "{game:?} {key}");
        }
    }
}

/// The cloud of a lingering potion or a dragon's breath says what it is of.
#[test]
fn clouds_name_their_particle() {
    for game in versions() {
        // (1.8.9 has none, 1.12.2 a number the page knows)
        if legacy(game) {
            continue;
        }
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        bot.spawn_object(9, 0, "area_effect_cloud", 0);
        w.tick(&mut bot);
        assert!(!w.page.meta.contains_key(&9), "{game:?}");
        if bot.inv() == Inv::V1_16_5 {
            let id = (0..72).find(|&i| crate::moments::name_1_16(i) == Some("dragon_breath"));
            let mut b = Vec::new();
            varint(&mut b, id.unwrap());
            bot.metadata(9, 10, 15, &b);
            w.tick(&mut bot);
            assert_eq!(
                w.page.meta[&9]["particle"],
                json!({"name": "dragon_breath"})
            );
            continue;
        }
        let of = |kind: i32, more: &[u8]| {
            let mut b = Vec::new();
            varint(&mut b, kind);
            b.extend(more);
            b
        };
        let named = |name: &str, more: &[u8]| {
            let is = |kind: &i32| {
                let p = crate::moments::particle(bot.inv(), &of(*kind, more).into());
                p.is_some_and(|(p, _)| p["name"] == name)
            };
            of((0..200).find(is).unwrap(), more)
        };
        let green = (0x8033_cc66u32 as i32).to_be_bytes();
        let potion = named("entity_effect", &green);
        let breath = named("dragon_breath", &1.5f32.to_be_bytes());
        bot.metadata(9, 10, 16, &potion);
        w.tick(&mut bot);
        let cloud = &w.page.meta[&9]["particle"];
        assert_eq!(
            (&cloud["name"], &cloud["color"]),
            (&json!("entity_effect"), &json!(0x33_cc66))
        );
        assert!(
            (cloud["alpha"].as_f64().unwrap() - 0.5).abs() < 0.01,
            "{game:?}"
        );
        bot.metadata(9, 10, 16, &breath);
        w.tick(&mut bot);
        let want = json!({"name": "dragon_breath", "power": 1.5});
        assert_eq!(w.page.meta[&9]["particle"], want, "{game:?}");
    }
}

/// A rocket that pulls somebody, a boat over bubbles, a piglin that does not mind the overworld.
#[test]
fn pulled_shaken_and_immune() {
    for game in versions() {
        if game == GameVersion::V1_8_9 {
            continue;
        }
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        bot.spawn_object(9, 76, "firework_rocket", 0);
        w.tick(&mut bot);
        // the target's id: plain, from 1.13 on one more (0: nobody)
        let (index, ty, more) = match bot.inv() {
            Inv::V1_12 => (7, 1, 0),
            Inv::V1_16_5 => (8, 17, 1),
            _ => (9, 19, 1),
        };
        let pulls = |w: &Watcher| -> Option<Value> {
            w.page.meta.get(&9)?.get("attached_to_target").cloned()
        };
        // (the bot has id 1)
        for (id, want) in [(7, json!(7)), (1, json!(SELF))] {
            bot.metadata(9, index, ty, &[id + more]);
            w.tick(&mut bot);
            assert_eq!(pulls(&w), Some(want), "{game:?}");
        }
        bot.metadata(9, index, ty, &[0]);
        w.tick(&mut bot);
        assert_eq!(pulls(&w), None, "{game:?}: nobody any more");
        if legacy(game) {
            continue;
        }
        let new = modern(game);
        bot.spawn_object(5, 0, if new { "oak_boat" } else { "boat" }, 0);
        w.tick(&mut bot);
        bot.metadata(5, 13, 1, &[60]);
        w.tick(&mut bot);
        assert_eq!(w.page.meta[&5]["bubble_time"], 60, "{game:?}");
        if new {
            bot.spawn_object(6, 0, "piglin", 0);
            w.tick(&mut bot);
            bot.metadata(6, 16, 8, &[1]);
            w.tick(&mut bot);
            assert_eq!(w.page.meta[&6]["immune_to_zombification"], true, "{game:?}");
        }
    }
}

/// The inventory and a window, slot by slot.
#[test]
fn slots_on_every_version() {
    for game in versions() {
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        w.tick(&mut bot);
        let empty = json!({"held": 0, "slots": {}});
        assert_eq!(w.page.panels[&p2::s::INVENTORY2], empty, "{game:?}");
        assert_eq!(w.page.panels[&p2::s::WINDOW], Value::Null);
        bot.put(44, Some(Stack::new(item(game, "stone"), 3, 0)));
        let f = w.tick(&mut bot);
        let stone = json!({"id": "minecraft:stone", "count": 3});
        let patch: Value = serde_json::from_slice(&of(&f, p2::s::INVENTORY2)[0]).unwrap();
        assert_eq!(
            patch,
            json!({"slots": {"44": stone}}),
            "{game:?}: only the slot"
        );
        assert_eq!(count(&w.tick(&mut bot), p2::s::INVENTORY2), 0);

        let kind = WindowKind::Chest { rows: 6 };
        (bot.inventory).on_open_window(3, Some(kind), "\"Loot\"".into());
        let mut items = vec![None; 90];
        items[0] = Some(Stack::new(item(game, "diamond"), 64, 0));
        bot.inventory.on_window_items(3, items);
        w.tick(&mut bot);
        let win = &w.page.panels[&p2::s::WINDOW];
        assert_eq!(
            (&win["id"], &win["kind"], &win["title"], &win["size"]),
            (
                &json!(3),
                &json!("minecraft:generic_9x6"),
                &json!("Loot"),
                &json!(90)
            ),
            "{game:?}"
        );
        let diamonds = json!({"id": "minecraft:diamond", "count": 64});
        assert_eq!(win["slots"], json!({"0": diamonds}), "{game:?}");
        bot.inventory.on_window_property(3, 1, 7);
        bot.inventory.on_set_slot(3, 0, None);
        let f = w.tick(&mut bot);
        let patch: Value = serde_json::from_slice(&of(&f, p2::s::WINDOW)[0]).unwrap();
        assert_eq!(patch, json!({"props": {"1": 7}, "slots": {"0": null}}));
        bot.inventory.on_close_window();
        w.tick(&mut bot);
        assert_eq!(w.page.panels[&p2::s::WINDOW], Value::Null, "{game:?}");
    }
}

/// Moments go out once, only near ones, and only to pages that want them.
#[test]
fn moments_of_a_tick() {
    use crate::protocol::event;
    let event = |f: &TickFrames| of(f, s::EVENTS).pop();
    for game in versions() {
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        bot.spawn_player(7);
        w.tick(&mut bot);
        let say = |w: &mut Watcher, bot: &Player, id: i32, body: Vec<u8>| {
            w.feed.moment(id, &body.into(), bot);
        };
        // the other player strikes with the off hand; one nobody knows does too
        say(&mut w, &bot, bot.wire.animation, vec![7, 3]);
        say(&mut w, &bot, bot.wire.animation, vec![99, 3]);
        let f = w.tick(&mut bot);
        let want = [1, 0, 7, 0, 0, 0, event::OFF_HAND];
        assert_eq!(event(&f), Some(want.to_vec()), "{game:?}");
        assert_eq!(event(&w.tick(&mut bot)), None, "once");

        let layout = if legacy(game) {
            ghast_protocol::types::PositionLayout::Xyz
        } else {
            ghast_protocol::types::PositionLayout::Xzy
        };
        let world_event = |x: i32| {
            let mut b = 2000i32.to_be_bytes().to_vec();
            let at = BlockPos::new(x, 64, 0).pack(layout).unwrap();
            b.extend(at.to_be_bytes());
            b.extend(4i32.to_be_bytes());
            b.push(0);
            b
        };
        let id = bot.wire.world_event;
        for x in [5, 500] {
            say(&mut w, &bot, id, world_event(x));
        }
        let f = w.tick(&mut bot);
        let all = of(&f, p2::s::WORLDEVENT);
        let read = p2::read_world_events(&mut Reader::new(&all[0])).unwrap();
        assert_eq!(
            (all.len(), read),
            (1, vec![([5, 64, 0], 2000, 4)]),
            "{game:?}"
        );
        // nobody wants effects
        w.feed.want(p2::channel::HUD);
        say(&mut w, &bot, id, world_event(5));
        assert_eq!(w.feed.tick(&bot).fx, None);
        // more than a page could draw
        w.feed.want(p2::channel::ALL);
        for _ in 0..1000 {
            say(&mut w, &bot, id, world_event(5));
        }
        let f = w.feed.tick(&bot);
        let many = p2::read_world_events(&mut Reader::new(&of(&f, p2::s::WORLDEVENT)[0]));
        assert_eq!(many.unwrap().len(), 64, "{game:?}");
    }
}

/// A channel nobody wants is not told, one that is wanted again begins anew.
#[test]
fn channels_nobody_wants() {
    let game = versions()[0];
    let (mut w, mut bot) = (Watcher::new(), Player::new(game));
    w.tick(&mut bot);
    w.feed.want(p2::channel::FX);
    bot.put(36, Some(Stack::new(1, 1, 0)));
    bot.tick += 1;
    let f = w.feed.tick(&bot);
    assert_eq!((&f.hud, &f.social), (&None, &None));
    assert!(w.feed.panels_snapshot(p2::channel::ALL).is_empty(), "stale");
    // (what the picture needs of the bot comes anyway)
    assert_eq!(count(&f, p2::s::EQUIP2), 1);
    w.page.tick(&f);
    w.feed.want(p2::channel::ALL);
    let f = w.tick(&mut bot);
    let first: Value = serde_json::from_slice(&of(&f, p2::s::INVENTORY2)[0]).unwrap();
    let stone = json!({"id": "minecraft:stone"});
    assert_eq!(
        first,
        json!({"clear": true, "held": 0, "slots": {"36": stone}})
    );
}

/// The frames a page was sent.
#[derive(Clone, Default)]
struct Sent(Arc<std::sync::Mutex<Vec<Bytes>>>);

impl crate::stream::Out for Sent {
    fn send(&mut self, frame: Bytes) -> bool {
        self.0.lock().unwrap().push(frame);
        true
    }
    fn buffered(&self) -> usize {
        0
    }
    fn is_open(&self) -> bool {
        true
    }
    fn terminate(&mut self) {}
}

impl Sent {
    fn frames(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    /// What the page holds after them.
    fn page(&self) -> Page {
        let mut page = Page::default();
        for f in self.0.lock().unwrap().iter() {
            page.play(f);
        }
        page
    }
}

/// A page that hides its panels and shows them again a thousand times is told them once, with the
/// next tick, and then holds what the others hold.
#[test]
fn a_page_that_cannot_decide_is_told_once() {
    let viewer = crate::Viewer::new_inline(crate::ViewerConfig::new("Bot"));
    let hub = viewer.hub();
    let mut bot = Player::new(versions()[0]);
    bot.put(36, Some(Stack::new(1, 1, 0)));
    let (steady, nervous) = (Sent::default(), Sent::default());
    hub.add_revision(2, Box::new(steady.clone()), "fp", 1 << 20, true);
    let id = hub.add_revision(2, Box::new(nervous.clone()), "fp", 1 << 20, true);
    bot.tick += 1;
    hub.tick(&bot);
    assert_eq!(nervous.page(), steady.page());
    let before = nervous.frames();
    for _ in 0..1000 {
        hub.want(id, 0);
        hub.want(id, p2::channel::ALL);
    }
    assert_eq!(nervous.frames(), before, "without a tick");
    // (a line that comes with that tick is there once, too)
    bot.chat.push(ghast_client::ChatMessage::from_json(
        r#"{"text":"hello"}"#.into(),
        ghast_client::common::ChatPosition::Chat,
        None,
    ));
    bot.tick += 1;
    hub.tick(&bot);
    let page = nervous.page();
    assert_eq!(page, steady.page());
    assert_eq!(page.chat.len(), 1);
    let last = nervous.0.lock().unwrap().last().cloned().unwrap();
    let told = messages(&last).map(Result::unwrap);
    assert_eq!(told.filter(|m| m.ty == p2::s::INVENTORY2).count(), 1);
}

/// A face of the player list that came is told with the list's next turn. Items and entities are
/// not read again for it.
#[cfg(feature = "download")]
#[test]
fn a_face_is_only_about_the_list() {
    use base64::Engine as _;
    // (nobody listens there: the download fails, and the test puts the picture)
    let host = "127.0.0.1:1";
    let url = format!("http://{host}/texture/a");
    let skins = Arc::new(SkinStore::new(vec![host.to_string()]));
    let mut w = Watcher {
        feed: feed_with(Arc::clone(&skins)),
        page: Page::default(),
    };
    let mut bot = Player::new(GameVersion::V1_8_9);
    let config = Config::default().with_skins(true);
    bot.tracker = Box::new(ghast_entity::v1_8::Tracker::new(config));
    // add one player: name, one unsigned property, survival, ping 0, no name of its own
    let textures = json!({"textures": {"SKIN": {"url": url}}}).to_string();
    let textures = base64::engine::general_purpose::STANDARD.encode(textures);
    let mut b = vec![0, 1];
    b.extend([7; 16]);
    b.extend(b"\x03Eve\x01\x08textures");
    varint(&mut b, textures.len() as i32);
    b.extend(textures.as_bytes());
    b.extend([0; 4]);
    bot.tracker.apply(cb::id::PLAYER_INFO, b);
    w.tick(&mut bot);
    let row = |w: &Watcher| {
        w.page.panels[&p2::s::TABLIST]["players"]["07070707-0707-0707-0707-070707070707"].clone()
    };
    assert_eq!(row(&w)["name"], "Eve");
    assert!(row(&w).get("skin").is_none());
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while skins.loading(&url) {
        assert!(std::time::Instant::now() < end, "still loading");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let path = skins.put(&url, vec![1]);
    w.feed.poll_skins(None, &mut Vec::new());
    assert!(!w.feed.items_again, "items are read again");
    for _ in 0..20 {
        w.tick(&mut bot);
    }
    assert_eq!(row(&w)["skin"], path);
}

/// Player 7 of [`Player::spawn_player`] as an NPC: a tab entry with a skin, which the server takes
/// away again.
struct Npc {
    bot: Player,
    skins: Arc<SkinStore>,
    /// The served path of its skin.
    path: String,
    entry: (i32, Vec<u8>),
    gone: (i32, Vec<u8>),
}

impl Npc {
    fn new(game: GameVersion) -> Self {
        use base64::Engine as _;
        let host = "127.0.0.1:1";
        let url = format!("http://{host}/texture/a");
        let skins = Arc::new(SkinStore::new(vec![host.to_string()]));
        let path = skins.put(&url, vec![1]);
        let mut bot = Player::new(game);
        let config = Config::default().with_skins(true);
        let textures = json!({"textures": {"SKIN": {"url": url}}}).to_string();
        let textures = base64::engine::general_purpose::STANDARD.encode(textures);
        let mut entry = vec![u8::from(modern(game)), 1];
        entry.extend([7; 16]);
        entry.extend(b"\x03Eve\x01\x08textures");
        varint(&mut entry, textures.len() as i32);
        entry.extend(textures.as_bytes());
        // no signature; up to 1.16.5 then survival, ping 0, no name of its own
        entry.extend(vec![0; if modern(game) { 1 } else { 4 }]);
        let mut gone = if modern(game) { vec![1] } else { vec![4, 1] };
        gone.extend([7; 16]);
        let (add, remove);
        (bot.tracker, add, remove) = match game {
            GameVersion::V1_8_9 => {
                let id = ghast_protocol::v1_8::play::clientbound::id::PLAYER_INFO;
                let t = ghast_entity::v1_8::Tracker::new(config);
                (Box::new(t) as Box<dyn Track>, id, id)
            }
            GameVersion::V1_16_5 => {
                let id = ghast_protocol::v1_16_5::play::clientbound::id::PLAYER_INFO;
                let t = ghast_entity::v1_16_5::Tracker::new(config);
                (Box::new(t) as Box<dyn Track>, id, id)
            }
            #[cfg(feature = "v26_4")]
            GameVersion::V26_4_1 => {
                use ghast_protocol::v26_4::play::clientbound::id;
                let t = ghast_entity::v26_4::Tracker::new(config);
                let t = Box::new(t) as Box<dyn Track>;
                (t, id::PLAYER_INFO, id::PLAYER_REMOVE)
            }
            other => panic!("{other:?}"),
        };
        Npc {
            bot,
            skins,
            path,
            entry: (add, entry),
            gone: (remove, gone),
        }
    }

    fn list(&mut self) {
        self.bot.tracker.apply(self.entry.0, self.entry.1.clone());
    }

    fn unlist(&mut self) {
        self.bot.tracker.apply(self.gone.0, self.gone.1.clone());
        let uuid = self.bot.entities().unwrap().get(7).unwrap().uuid();
        assert!(self.bot.entities().unwrap().player_info(&uuid).is_none());
    }

    fn check(&self, page: &Page, what: &str) {
        let game = self.bot.game;
        assert_eq!(page.meta[&7]["name"], "Eve", "{game:?} {what}");
        let skin = String::from_utf8_lossy(&page.skins[&7]);
        assert!(skin.contains(&self.path), "{game:?} {what}: {skin}");
    }
}

/// Servers list an NPC, spawn it and take it from the list again: the client keeps what it looked
/// up first.
#[test]
fn an_npc_keeps_its_skin_and_name() {
    let all = [
        GameVersion::V1_8_9,
        GameVersion::V1_16_5,
        GameVersion::V26_4_1,
    ];
    for game in all.into_iter().filter(|v| versions().contains(v)) {
        let mut npc = Npc::new(game);
        let mut w = Watcher {
            feed: feed_with(Arc::clone(&npc.skins)),
            page: Page::default(),
        };
        npc.list();
        npc.bot.spawn_player(7);
        w.tick(&mut npc.bot);
        npc.check(&w.page, "listed");
        npc.unlist();
        // (its metadata is told anew)
        npc.bot.flags(7, 2);
        for _ in 0..30 {
            w.tick(&mut npc.bot);
        }
        npc.check(&w.page, "not listed");
        let names: Vec<String> = (w.feed.panels.around(&npc.bot, &w.feed.people)).collect();
        assert_eq!(names, ["Eve"], "{game:?}: its team goes by its name");
        npc.bot.remove(7);
        w.tick(&mut npc.bot);
        assert!(w.feed.people.is_empty(), "{game:?}");

        // nobody watched while it was in the list
        let mut npc = Npc::new(game);
        let mut w = Watcher {
            feed: feed_with(Arc::clone(&npc.skins)),
            page: Page::default(),
        };
        npc.list();
        npc.bot.spawn_player(7);
        for tick in 0..40 {
            if tick == 20 {
                npc.unlist();
            }
            npc.bot.tick += 1;
            w.feed.observe(&npc.bot);
        }
        w.tick(&mut npc.bot);
        npc.check(&w.page, "a page that came later");
        // the page leaves, and another one comes
        w.feed.idle();
        for _ in 0..10 {
            npc.bot.tick += 1;
            w.feed.observe(&npc.bot);
        }
        w.page = Page::default();
        w.tick(&mut npc.bot);
        npc.check(&w.page, "the second page");
    }
}

/// While nothing happens to the players nobody looks for their skins, and what is no player does
/// not have the teams told again.
#[test]
fn a_crowd_costs_little() {
    let mut npc = Npc::new(GameVersion::V1_8_9);
    let mut w = Watcher {
        feed: feed_with(Arc::clone(&npc.skins)),
        page: Page::default(),
    };
    npc.list();
    npc.bot.spawn_player(7);
    for _ in 0..3 {
        w.tick(&mut npc.bot);
    }
    let (before, crowd) = (npc.skins.uses(), w.feed.panels.crowd);
    for _ in 0..200 {
        w.tick(&mut npc.bot);
    }
    let uses = npc.skins.uses() - before;
    assert!((1..=20).contains(&uses), "{uses} times in 200 ticks");
    npc.bot.spawn_object(9, 2, "item", 1);
    w.tick(&mut npc.bot);
    assert_eq!(w.feed.panels.crowd, crowd);
    npc.bot.spawn_player(8);
    w.tick(&mut npc.bot);
    assert_eq!(w.feed.panels.crowd, crowd + 1);
}

/// The skin of a head among the items that could not be downloaded is asked for again some time,
/// not in every tick.
#[test]
fn an_items_skin_is_tried_again() {
    let mut w = Watcher::new();
    let mut bot = Player::new(versions()[0]);
    w.tick(&mut bot);
    // (as if its download had just failed)
    w.feed.item_waits.insert("http://t/1".into());
    w.tick(&mut bot);
    assert!(w.feed.item_waits.is_empty() && !w.feed.items_again);
    assert_eq!(w.feed.item_fails.len(), 1);
    while !w.feed.ticks.is_multiple_of(200) {
        assert_eq!(w.feed.item_fails.len(), 1);
        w.tick(&mut bot);
    }
    assert!(w.feed.item_fails.is_empty(), "read again");
}

/// A server that sends far more than anybody can see.
#[test]
fn a_hostile_server_is_cut_short() {
    let game = versions()[0];
    let (mut w, mut bot) = (Watcher::new(), Player::new(game));
    w.tick(&mut bot);
    // ten thousand players in the list
    let mut b = vec![0];
    varint(&mut b, 10_000);
    for i in 0..10_000u128 {
        b.extend((i + 1000).to_be_bytes());
        let name = format!("p{i:05}");
        b.push(name.len() as u8);
        b.extend(name.as_bytes());
        b.extend([0, 0, 0, 0]);
    }
    bot.tracker.apply(cb::id::PLAYER_INFO, b);
    let f = w.tick(&mut bot);
    let tab = &w.page.panels[&p2::s::TABLIST]["players"];
    assert_eq!(tab.as_object().unwrap().len(), limits::PLAYERS);
    assert_eq!(
        tab["00000000-0000-0000-0000-0000000003e8"]["name"],
        "p00000"
    );
    let size: usize = parts(&f).map(|p| p.len()).sum();
    assert!(size < 20_000, "{size}");
    // a window full of items with a megabyte of lore each
    let text = |s: String| Tag::String(s);
    let lore = List {
        elem_type: 8,
        items: (0..500).map(|_| text("x".repeat(2000))).collect(),
    };
    let display = Compound(vec![
        ("Name".into(), text("n".repeat(30_000))),
        ("Lore".into(), Tag::List(lore)),
    ]);
    let tag = Compound(vec![("display".into(), Tag::Compound(display))]);
    let root = NamedTag {
        name: String::new(),
        tag: Tag::Compound(tag),
    };
    let nbt = RawNbt::from_named(&root).unwrap();
    let heavy = Stack::new(1, 1, 0).with_nbt(Some(nbt));
    let kind = WindowKind::Chest { rows: 6 };
    (bot.inventory).on_open_window(3, Some(kind), "\"\"".into());
    (bot.inventory).on_window_items(3, vec![Some(heavy); 90]);
    let f = w.tick(&mut bot);
    let size: usize = parts(&f).map(|p| p.len()).sum();
    assert!((100_000..1_000_000).contains(&size), "{size}");
}

#[test]
fn entities_on_every_version() {
    for game in versions() {
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        let old = bot.inv() == Inv::V1_8;
        bot.spawn_player(7);
        // sand: 12 << 4 | 1 in the data is id | meta << 12
        let state = if legacy(game) { 12 | 1 << 12 } else { 66 };
        bot.spawn_object(8, 70, "falling_block", state);
        bot.spawn_object(9, 1, "arrow", 0);
        w.tick(&mut bot);
        let page = &w.page;
        let (player, sand) = (&page.spawns[&7], &page.spawns[&8]);
        assert_eq!(player.kind, crate::protocol::kind::PLAYER);
        let names = if old {
            ["player", "FallingSand"]
        } else {
            ["minecraft:player", "minecraft:falling_block"]
        };
        assert_eq!([&*player.ty, &*sand.ty], names, "{game:?}");
        assert_eq!(
            player.uuid,
            if old {
                player.uuid
            } else {
                0x07070707070707070707070707070707
            }
        );
        let native = if legacy(game) { 12 << 4 | 1 } else { 66 };
        assert_eq!(sand.data, native, "{game:?}");
        assert!((player.size[1] - 1.8).abs() < 0.01, "{game:?}");
        assert!(!page.worn.contains_key(&7), "{game:?}: naked");

        // nothing new: nothing said
        let f = w.tick(&mut bot);
        for ty in [p2::s::SPAWN2, p2::s::META, p2::s::EQUIP2, s::ESTATE] {
            assert_eq!(count(&f, ty), 0, "{game:?} {ty}");
        }

        // clothes, by the version's slots
        let armour = if old { 1 } else { 2 };
        bot.equip(7, 0, "diamond_sword");
        bot.equip(7, armour, "leather_boots");
        bot.equip(7, armour + 3, "golden_helmet");
        if !old {
            bot.equip(7, 1, "shield");
        }
        let f = w.tick(&mut bot);
        assert_eq!(count(&f, p2::s::EQUIP2), 1, "{game:?}: one message");
        let worn = &w.page.worn[&7];
        assert_eq!(worn["main"]["id"], "minecraft:diamond_sword", "{game:?}");
        assert_eq!(worn["main"]["max"], 1561, "{game:?}");
        assert_eq!(worn["feet"]["id"], "minecraft:leather_boots", "{game:?}");
        assert_eq!(worn["head"]["id"], "minecraft:golden_helmet", "{game:?}");
        assert_eq!(worn.get("off").is_some(), !old, "{game:?}");

        // on fire, sneaking, invisible
        bot.flags(7, 1 | 2 | 0x20);
        w.tick(&mut bot);
        let state = eflag::FIRE | eflag::SNEAK | eflag::INVISIBLE;
        assert_eq!(w.page.estate[&7], (state, 0), "{game:?}");
        // (0x10: uses its item in 1.8, swims later)
        bot.flags(7, 0x10);
        w.tick(&mut bot);
        let uses = if old { Some(&(eflag::USE, 0)) } else { None };
        assert_eq!(w.page.estate.get(&7), uses, "{game:?}");

        bot.remove(7);
        w.tick(&mut bot);
        assert!(!w.page.spawns.contains_key(&7));
    }
}

#[test]
fn riders_and_leashes() {
    for game in versions() {
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        let boat = if modern(game) { "oak_boat" } else { "boat" };
        bot.spawn_object(5, 1, boat, 0);
        bot.spawn_player(7);
        bot.spawn_player(8);
        w.tick(&mut bot);
        assert!(w.page.estate.is_empty() || w.page.estate.keys().all(|&k| k == SELF));
        if bot.inv() == Inv::V1_8 {
            bot.ride(5, &[7]);
            w.tick(&mut bot);
            assert_eq!(w.page.estate[&7], (0, 6));
        } else {
            bot.ride(5, &[7, 8]);
            w.tick(&mut bot);
            assert_eq!((w.page.estate[&7], w.page.estate[&8]), ((0, 6), (0, 6)));
            let seat = |p: &Page, id| p.meta.get(&id).and_then(|m| m.get("seat").cloned());
            assert_eq!((seat(&w.page, 7), seat(&w.page, 8)), (None, Some(json!(1))));
        }
        // held by the bot, then by a player (1.12.2 ties only mobs)
        if !legacy(game) {
            bot.leash(8, 1);
            w.tick(&mut bot);
            assert_eq!(w.page.meta[&8]["leash_holder"], SELF, "{game:?}");
        }
        if game == GameVersion::V1_12_2 {
            continue;
        }
        bot.leash(8, 7);
        w.tick(&mut bot);
        assert_eq!(w.page.meta[&8]["leash_holder"], 7, "{game:?}");
    }
}

/// From 1.16 on lightning comes as an entity.
#[test]
fn lightning_is_no_entity_for_the_page() {
    for game in versions() {
        if legacy(game) {
            continue;
        }
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        w.tick(&mut bot);
        bot.spawn_object(9, 0, "lightning_bolt", 0);
        let f = w.tick(&mut bot);
        assert_eq!((count(&f, s::LIGHTNING), w.page.spawns.len()), (1, 0));
        assert_eq!(count(&w.tick(&mut bot), s::LIGHTNING), 0, "once");
    }
}

/// The bot from behind: what it holds and wears, wings, a bed.
#[test]
fn the_bot_is_dressed() {
    for game in versions() {
        let (mut w, mut bot) = (Watcher::new(), Player::new(game));
        w.tick(&mut bot);
        assert_eq!(w.page.worn[&SELF], json!({}), "{game:?}: said to be naked");
        bot.put(36, Some(Stack::new(item(game, "stone"), 3, 0)));
        bot.put(5, Some(Stack::new(item(game, "iron_helmet"), 1, 0)));
        w.tick(&mut bot);
        let worn = &w.page.worn[&SELF];
        assert_eq!(worn["main"], json!({"id": "minecraft:stone", "count": 3}));
        assert_eq!(worn["head"]["id"], "minecraft:iron_helmet", "{game:?}");
        bot.gliding = true;
        w.tick(&mut bot);
        assert_eq!(w.page.meta[&SELF]["pose"], "fall_flying");
        (bot.gliding, bot.bed) = (false, Some([3, 64, -5]));
        w.tick(&mut bot);
        let meta = &w.page.meta[&SELF];
        assert_eq!(
            (&meta["pose"], &meta["sleeping_pos"]),
            (&json!("sleeping"), &json!([3, 64, -5]))
        );
        assert_eq!(w.page.estate[&SELF].0 & eflag::SLEEP, eflag::SLEEP);

        // a new session: the page forgets the old clothes and poses
        bot.bed = None;
        bot.put(36, None);
        bot.put(5, None);
        bot.joined = true;
        w.tick(&mut bot);
        assert_eq!(
            (&w.page.meta[&SELF], &w.page.worn[&SELF]),
            (&json!({}), &json!({}))
        );
        assert_eq!(w.page.estate[&SELF], (0, 0), "{game:?}");
    }
}

/// `world_border`, as 1.8.9 to 1.16.5 have it (26.x has a packet for each of these).
fn border_packet(action: i32, a: f64, b: f64, ms: i64) -> cb::WorldBorder {
    let moves = matches!(action, 1 | 3);
    cb::WorldBorder {
        action,
        radius: (action == 0).then_some(a),
        x: matches!(action, 2 | 3).then_some(100.5),
        z: matches!(action, 2 | 3).then_some(-10_000_000.5),
        old_radius: moves.then_some(a),
        new_radius: moves.then_some(b),
        speed: moves.then_some(ms),
        portal_boundary: (action == 3).then_some(29_999_984),
        warning_time: matches!(action, 3 | 4).then_some(15),
        warning_blocks: matches!(action, 3 | 5).then_some(5),
    }
}

/// A server with a smaller `max-world-size` ends there, however wide its border says it is.
#[test]
fn the_border_has_the_servers_limit() {
    let told = |f: &TickFrames| -> Vec<Value> {
        let all = of(f, p2::s::BORDER);
        (all.iter().map(|b| serde_json::from_slice(b).unwrap())).collect()
    };
    let (mut w, mut bot) = (Watcher::new(), Player::new(GameVersion::V1_8_9));
    let limited = |max: i32| cb::WorldBorder {
        x: Some(0.0),
        z: Some(0.0),
        portal_boundary: Some(max),
        ..border_packet(3, 59_999_968.0, 59_999_968.0, 0)
    };
    bot.world.apply_world_border(&limited(29_999_984));
    assert_eq!(told(&w.tick(&mut bot)), [json!(null); 0]);
    bot.world.apply_world_border(&limited(1000));
    let at_1000 = json!({
        "x": 0.0, "z": 0.0, "size": 59_999_968.0, "max": 1000, "warnBlocks": 5, "warnTime": 15
    });
    assert_eq!(told(&w.tick(&mut bot)), [at_1000]);
    assert_eq!(told(&w.tick(&mut bot)), [json!(null); 0]);
    // the usual limit again: nobody gets there
    bot.world.apply_world_border(&limited(29_999_984));
    assert_eq!(told(&w.tick(&mut bot)), [json!(null)]);
}

/// The border goes out when it changes, whole and once: not while it moves, nor when it comes to
/// rest; the page moves it by the ticks.
#[test]
fn the_border_is_told_once() {
    let told = |f: &TickFrames| -> Vec<Value> {
        let all = of(f, p2::s::BORDER);
        (all.iter().map(|b| serde_json::from_slice(b).unwrap())).collect()
    };
    let (mut w, mut bot) = (Watcher::new(), Player::new(GameVersion::V1_8_9));
    let quiet = |w: &mut Watcher, bot: &mut Player, ticks: usize| {
        for _ in 0..ticks {
            assert_eq!(told(&w.tick(bot)), [json!(null); 0]);
        }
    };
    // nobody has set one: 60 million blocks
    quiet(&mut w, &mut bot, 3);
    // the server says so, too
    let common = border_packet(0, 59_999_968.0, 0.0, 0);
    bot.world.apply_world_border(&common);
    quiet(&mut w, &mut bot, 2);

    // an island's, in several packets of one tick
    bot.world.apply_world_border(&border_packet(2, 0.0, 0.0, 0));
    bot.world
        .apply_world_border(&border_packet(0, 300.0, 0.0, 0));
    bot.world
        .apply_world_border(&border_packet(0, 100.0, 0.0, 0));
    let still =
        json!({"x": 100.5, "z": -10_000_000.5, "size": 100.0, "warnBlocks": 5, "warnTime": 15});
    assert_eq!(told(&w.tick(&mut bot)), [still]);
    quiet(&mut w, &mut bot, 50);

    // it closes in: 100 to 40 in 6.02 s, of which 50 ms are over when the tick ends
    bot.world
        .apply_world_border(&border_packet(3, 100.0, 40.0, 6020));
    let got = told(&w.tick(&mut bot));
    assert_eq!(got.len(), 1);
    let (from, at) = (got[0]["size"].as_f64().unwrap(), bot.tick);
    assert_eq!(
        (&got[0]["to"], &got[0]["left"], &got[0]["at"]),
        (&json!(40.0), &json!(5970), &json!(at))
    );
    for _ in 0..125 {
        quiet(&mut w, &mut bot, 1);
        // where the page has it
        let t = ((bot.tick - at) as f64 * 50.0 / 5970.0).min(1.0);
        let page = from + (40.0 - from) * t;
        let real = bot.world.border().size();
        assert!((page - real).abs() < 1e-4, "{page} for {real}");
    }

    // only the warning, then away with it while it moves
    let warn = cb::WorldBorder {
        warning_blocks: Some(9),
        ..border_packet(5, 0.0, 0.0, 0)
    };
    bot.world.apply_world_border(&warn);
    assert_eq!(told(&w.tick(&mut bot))[0]["warnBlocks"], 9);
    bot.world
        .apply_world_border(&border_packet(1, 40.0, 80.0, 60_000));
    assert_eq!(told(&w.tick(&mut bot))[0]["to"], 80.0);
    quiet(&mut w, &mut bot, 5);

    // into another world with one like it: told again after the RESET
    bot.joined = true;
    let f = w.tick(&mut bot);
    assert_eq!(told(&f).len(), 1);
    assert!(f.notices.contains(&Notice::Reset));
    bot.joined = false;
    // numbers that are none, and the common one again
    bot.world
        .apply_world_border(&border_packet(0, f64::NAN, 0.0, 0));
    assert_eq!(told(&w.tick(&mut bot)), [json!(null)]);
    quiet(&mut w, &mut bot, 2);
    let home = cb::WorldBorder {
        x: Some(0.0),
        z: Some(0.0),
        ..border_packet(2, 0.0, 0.0, 0)
    };
    bot.world.apply_world_border(&home);
    bot.world.apply_world_border(&common);
    quiet(&mut w, &mut bot, 2);
}
