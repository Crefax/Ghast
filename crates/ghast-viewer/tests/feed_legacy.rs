//! 1.12.2 and 1.16.5 sessions through the feed, headless: the column the client keeps (read
//! whole, as the real client gives it), block changes, the hotbar and its text, a mob and its
//! hurt / death events, all mapped onto the page's 1.8 blocks, items and models. The worlds are
//! `0..256` high, so page y = world y.

use std::io::Read as _;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use ghast_client::{GameVersion, Health, Pose, RawInbound, Vec3};
use ghast_entity::Entities;
use ghast_inventory::Stack;
use ghast_protocol::BlockPos;
use ghast_viewer::protocol::{Reader, decode_column, kind, messages, s};
use ghast_viewer::stream::Out;
use ghast_viewer::{BotView, Viewer, ViewerConfig};
use ghast_world::Column;

struct Fake {
    game: GameVersion,
    tick: u64,
    pose: Pose,
    column: Column,
    hotbar: Vec<Stack>,
    updates: Vec<(BlockPos, u32)>,
    entities: Option<Entities>,
    raw: Vec<RawInbound>,
}

impl BotView for Fake {
    fn tick(&self) -> u64 {
        self.tick
    }
    fn version(&self) -> GameVersion {
        self.game
    }
    fn pose(&self) -> Pose {
        self.pose
    }
    fn entity_id(&self) -> i32 {
        1
    }
    fn health(&self) -> Health {
        Health::default()
    }
    fn held_slot(&self) -> u8 {
        0
    }
    fn hotbar(&self, k: usize) -> Option<&Stack> {
        self.hotbar.get(k)
    }
    fn armor(&self, _a: usize) -> Option<&Stack> {
        None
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
    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        (cx, cz) == (0, 0)
    }
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.is_column_loaded(x >> 4, z >> 4)
            .then(|| u32::from(self.column.raw(x, y, z)))
    }
    fn column(&self, cx: i32, cz: i32) -> Option<&Column> {
        self.is_column_loaded(cx, cz).then_some(&self.column)
    }
    fn entities(&self) -> Option<&Entities> {
        self.entities.as_ref()
    }
    fn block_updates(&self) -> &[(BlockPos, u32)] {
        &self.updates
    }
    fn raw(&self) -> &[RawInbound] {
        &self.raw
    }
    fn joined(&self) -> bool {
        false
    }
    fn respawned(&self) -> bool {
        false
    }
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Bytes>>>);

impl Out for Capture {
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

impl Capture {
    fn take(&self) -> Vec<(u8, Vec<u8>)> {
        let frames = std::mem::take(&mut *self.0.lock().unwrap());
        frames
            .iter()
            .flat_map(|f| {
                messages(f)
                    .map(|m| {
                        let m = m.unwrap();
                        (m.ty, m.body.to_vec())
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

/// What one version's session holds and how the page must show it.
struct Case {
    game: GameVersion,
    label: &'static str,
    /// The version's states: stone, grass block, and a block 1.8 does not have.
    stone: u16,
    grass: u16,
    new_block: u16,
    /// `new_block` on the page.
    new_block_drawn: u16,
    /// A block change: the version's state and its page state.
    update: (u32, u16),
    /// Hotbar: (stack, page `(id, meta)`, registry id, stand-in).
    hotbar: Vec<(Stack, (u16, u16), &'static str, bool)>,
    /// A mob: its spawn, and its 1.8 name, label and registry id on the page.
    mob: (i32, Bytes),
    mob_drawn: (&'static str, &'static str, &'static str, bool),
}

fn run(case: Case) {
    let mut column = Column::empty();
    for x in 0..16 {
        for z in 0..16 {
            for y in 0..3 {
                column.set_raw(x, y, z, case.stone);
            }
            column.set_raw(x, 3, z, case.grass);
        }
    }
    for y in 4..=6 {
        column.set_raw(5, y, 5, case.new_block);
    }
    let viewer = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2));
    let hub = viewer.hub();
    let mut bot = Fake {
        game: case.game,
        tick: 1,
        pose: Pose {
            pos: Vec3::new(8.5, 4.0, 8.5),
            on_ground: true,
            ..Pose::default()
        },
        column,
        hotbar: case.hotbar.iter().map(|h| h.0.clone()).collect(),
        updates: Vec::new(),
        entities: None,
        raw: Vec::new(),
    };
    hub.tick(&bot);
    let cap = Capture::default();
    let _id = hub.add(Box::new(cap.clone()), "fp", 1 << 20, true);
    let first = cap.take();
    let hello: serde_json::Value = serde_json::from_slice(&first[0].1).unwrap();
    assert_eq!(hello["game"], case.label);
    assert_eq!(hello["drawnWith"], "1.8.9");
    assert_eq!(hello["worldMinY"], 0);
    let state: serde_json::Value = serde_json::from_slice(&first[1].1).unwrap();
    assert_eq!(state["inGame"], true, "{state}");
    assert_eq!(state["game"], case.label);
    hub.tick(&bot);
    bot.tick += 1;
    hub.tick(&bot);
    let msgs = cap.take();

    // The column, unshifted, mapped.
    let body = &msgs.iter().find(|m| m.0 == s::CHUNK).expect("a column").1;
    let mut raw = Vec::new();
    flate2::read::DeflateDecoder::new(&body[9..])
        .read_to_end(&mut raw)
        .unwrap();
    let col = decode_column(&raw).unwrap();
    let at = |y: usize, x: usize, z: usize| {
        col.sections
            .iter()
            .find(|s| usize::from(s.y) == y >> 4)
            .map_or(0, |s| s.states[((y & 15) << 8) | (z << 4) | x])
    };
    assert_eq!(at(0, 0, 0), 1 << 4, "stone");
    assert_eq!(at(3, 0, 0), 2 << 4, "grass");
    assert_eq!(at(5, 5, 5), case.new_block_drawn, "the new block");
    assert_eq!(at(4, 0, 0), 0, "air");

    // The pose, unshifted.
    let pose = &msgs.iter().find(|m| m.0 == s::POSE).unwrap().1;
    let mut r = Reader::new(pose);
    let _t = r.f64().unwrap();
    let _tick = r.u32().unwrap();
    assert_eq!(
        (r.f64().unwrap(), r.f64().unwrap(), r.f64().unwrap()),
        (8.5, 4.0, 8.5)
    );

    // The hotbar in 1.8 ids; the text has the truth.
    let inv = &msgs.iter().find(|m| m.0 == s::INVENTORY).unwrap().1;
    let mut r = Reader::new(inv);
    assert_eq!(r.u8().unwrap(), 0);
    let items = &msgs.iter().find(|m| m.0 == s::ITEMS).expect("ITEMS").1;
    let j: serde_json::Value = serde_json::from_slice(items).unwrap();
    for (k, (st, drawn, id, stand_in)) in case.hotbar.iter().enumerate() {
        let slot = (r.u16().unwrap(), r.u16().unwrap(), r.u8().unwrap());
        assert_eq!(slot, (drawn.0, drawn.1, st.count() as u8), "slot {k}");
        assert_eq!(j["hotbar"][k]["id"], *id, "slot {k}");
        assert_eq!(j["hotbar"][k]["standIn"], *stand_in, "slot {k}");
        assert_eq!(
            j["hotbar"][k]["drawn"],
            serde_json::json!([drawn.0, drawn.1])
        );
    }

    // A block change, mapped.
    bot.updates = vec![(BlockPos::new(3, 4, 4), case.update.0)];
    bot.tick += 1;
    hub.tick(&bot);
    bot.updates.clear();
    let msgs = cap.take();
    let blocks = &msgs.iter().find(|m| m.0 == s::BLOCKS).unwrap().1;
    let mut r = Reader::new(blocks);
    assert_eq!(r.u16().unwrap(), 1);
    assert_eq!(
        (
            r.i32().unwrap(),
            r.u8().unwrap(),
            r.i32().unwrap(),
            r.u16().unwrap()
        ),
        (3, 4, 4, case.update.1)
    );

    // A mob: spawned with its 1.8 model name, its real type in the text.
    let mut ents = match case.game {
        GameVersion::V1_12_2 => {
            let mut t = ghast_entity::v1_12::Tracker::new(ghast_entity::Config::default());
            t.apply_body(case.mob.0, &case.mob.1).unwrap();
            (*t).clone()
        }
        _ => {
            let mut t = ghast_entity::v1_16_5::Tracker::new(ghast_entity::Config::default());
            t.apply_body(case.mob.0, &case.mob.1).unwrap();
            (*t).clone()
        }
    };
    bot.entities = Some(ents.clone());
    bot.tick += 1;
    hub.tick(&bot);
    let msgs = cap.take();
    let sp = &msgs.iter().find(|m| m.0 == s::SPAWN).expect("a SPAWN").1;
    let mut r = Reader::new(sp);
    assert_eq!(r.u32().unwrap(), 7);
    assert_eq!(r.u8().unwrap(), kind::MOB);
    let (name, label, ty, stand_in) = case.mob_drawn;
    assert_eq!(r.str().unwrap(), name);
    assert_eq!(r.str().unwrap(), label);
    assert_eq!(
        (r.f64().unwrap(), r.f64().unwrap(), r.f64().unwrap()),
        (10.0, 4.0, 10.0)
    );
    let text = msgs
        .iter()
        .filter(|m| m.0 == s::ENTITY)
        .map(|m| serde_json::from_slice::<serde_json::Value>(&m.1).unwrap())
        .find(|j| j["id"] == 7)
        .expect("the mob's ENTITY text");
    assert_eq!(text["type"], ty);
    assert_eq!(text["standIn"], stand_in);

    // (its hurt / death packets: the unit tests of `v1_12` / `v1_16_5`; `RawInbound` has no
    // public constructor)

    // gone: REMOVE
    ents = Entities::default();
    bot.entities = Some(ents);
    bot.tick += 1;
    hub.tick(&bot);
    assert!(cap.take().iter().any(|m| m.0 == s::REMOVE));
}

fn uuid(n: u128) -> ghast_protocol::types::Uuid {
    ghast_protocol::types::Uuid::from_u128(n)
}

#[test]
fn a_1_12_2_session_is_drawn_with_1_8_blocks_items_and_mobs() {
    use ghast_protocol::v1_12_2::play::clientbound as cb;
    let spawn = cb::SpawnEntityLiving {
        entity_id: 7,
        entity_uuid: uuid(7),
        r#type: 6, // stray
        x: 10.0,
        y: 4.0,
        z: 10.0,
        yaw: 0,
        pitch: 0,
        head_pitch: 0,
        velocity: ghast_protocol::defs::p47::types::Vec3i16 { x: 0, y: 0, z: 0 },
        metadata: Vec::new(),
    };
    let body = ghast_protocol::codec::encode_to_bytes(&spawn)
        .unwrap()
        .freeze();
    run(Case {
        game: GameVersion::V1_12_2,
        label: "1.12.2",
        stone: 1 << 4,
        grass: 2 << 4,
        // red concrete
        new_block: (251 << 4) | 14,
        new_block_drawn: (159 << 4) | 14,
        // a purpur block
        update: (201 << 4, 155 << 4),
        hotbar: vec![
            (
                Stack::new(278, 1, 0),
                (278, 0),
                "minecraft:diamond_pickaxe",
                false,
            ),
            (Stack::new(443, 1, 0), (299, 0), "minecraft:elytra", true),
            (Stack::new(251, 32, 5), (159, 5), "minecraft:concrete", true),
            (Stack::new(35, 3, 14), (35, 14), "minecraft:wool", false),
        ],
        mob: (cb::id::SPAWN_ENTITY_LIVING, body),
        mob_drawn: ("Skeleton", "Stray", "minecraft:stray", true),
    });
}

#[test]
fn a_1_16_5_session_is_drawn_with_1_8_blocks_items_and_mobs() {
    use ghast_data::v1_16_5::{Block, Item};
    use ghast_protocol::v1_16_5::play::clientbound as cb;
    let st = |n: &str| Block::from_name(n).unwrap().default_state().id();
    let it =
        |n: &str, count: i32| Stack::new(i32::from(Item::from_name(n).unwrap().id()), count, 0);
    let zombie = ghast_data::v1_16_5::entities()
        .iter()
        .find(|e| e.name == "zombie")
        .map(|e| i32::from(e.id))
        .unwrap();
    let spawn = cb::SpawnEntityLiving {
        entity_id: 7,
        entity_uuid: uuid(7),
        r#type: zombie,
        x: 10.0,
        y: 4.0,
        z: 10.0,
        yaw: 0,
        pitch: 0,
        head_pitch: 0,
        velocity: ghast_protocol::defs::p47::types::Vec3i16 { x: 0, y: 0, z: 0 },
    };
    let body = ghast_protocol::codec::encode_to_bytes(&spawn)
        .unwrap()
        .freeze();
    run(Case {
        game: GameVersion::V1_16_5,
        label: "1.16.5",
        stone: st("stone"),
        grass: Block::from_name("grass_block")
            .unwrap()
            .states()
            .find(|s| {
                s.get(ghast_data::v1_16_5::Property::from_name("snowy").unwrap()) == Some("false")
            })
            .unwrap()
            .id(),
        // crimson planks → dark oak planks
        new_block: st("crimson_planks"),
        new_block_drawn: (5 << 4) | 5,
        // blackstone → cobblestone
        update: (u32::from(st("blackstone")), 4 << 4),
        hotbar: vec![
            (
                it("diamond_pickaxe", 1),
                (278, 0),
                "minecraft:diamond_pickaxe",
                false,
            ),
            (
                it("crimson_planks", 32),
                (5, 5),
                "minecraft:crimson_planks",
                true,
            ),
            (
                it("netherite_ingot", 3),
                (265, 0),
                "minecraft:netherite_ingot",
                true,
            ),
            (it("red_wool", 3), (35, 14), "minecraft:red_wool", false),
        ],
        mob: (cb::id::SPAWN_ENTITY_LIVING, body),
        mob_drawn: ("Zombie", "Zombie", "minecraft:zombie", false),
    });
}
