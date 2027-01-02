//! Wire revision 2 out of real worlds: 1.8.9 columns made here, and the captured 26.x sessions of
//! ghast-world's tests.

#[cfg(any(feature = "v26_1", feature = "v26_3", feature = "v26_4"))]
mod captured;

use std::cell::Cell;
use std::io::Read as _;

use ghast_client::Vec3;
use ghast_protocol::nbt::{Compound, Tag};
use ghast_world::{BlockEntity, ColumnSnapshot, WorldConfig};
use serde_json::{Value, json};

use super::*;
use crate::protocol::{Reader, messages};

/// A world of some version.
trait Land {
    fn raw(&self, at: Pos) -> Option<u32>;
    fn snapshot(&self, cx: i32, cz: i32) -> Option<ColumnSnapshot>;
    fn loaded(&self, cx: i32, cz: i32) -> bool;
    fn count(&self) -> usize;
    fn tile(&self, at: Pos) -> Option<&BlockEntity>;
    fn height(&self) -> Option<(i32, i32)>;
}

impl Land for ghast_world::v1_8::World {
    fn raw(&self, [x, y, z]: Pos) -> Option<u32> {
        Some(u32::from(self.block_state(x, y, z)?.raw()))
    }
    fn snapshot(&self, cx: i32, cz: i32) -> Option<ColumnSnapshot> {
        self.column_snapshot(cx, cz)
    }
    fn loaded(&self, cx: i32, cz: i32) -> bool {
        self.is_column_loaded(cx, cz)
    }
    fn count(&self) -> usize {
        self.columns().len()
    }
    fn tile(&self, [x, y, z]: Pos) -> Option<&BlockEntity> {
        self.column(x >> 4, z >> 4)?.block_entity(x, y, z)
    }
    fn height(&self) -> Option<(i32, i32)> {
        None
    }
}

macro_rules! modern_land {
    ($($feature:literal $v:ident),*) => {$(
        #[cfg(feature = $feature)]
        impl Land for ghast_world::$v::World {
            fn raw(&self, [x, y, z]: Pos) -> Option<u32> {
                Some(u32::from(self.block_state(x, y, z)?.id()))
            }
            fn snapshot(&self, cx: i32, cz: i32) -> Option<ColumnSnapshot> {
                self.column_snapshot(cx, cz)
            }
            fn loaded(&self, cx: i32, cz: i32) -> bool {
                self.is_column_loaded(cx, cz)
            }
            fn count(&self) -> usize {
                self.columns().len()
            }
            fn tile(&self, [x, y, z]: Pos) -> Option<&BlockEntity> {
                self.block_entity(x, y, z)
            }
            fn height(&self) -> Option<(i32, i32)> {
                Some((self.min_y()?, self.height()?))
            }
        }
    )*};
}
modern_land!("v26_1" v26_1, "v26_3" v26_3, "v26_4" v26_4);

/// A bot standing in a world.
struct Bot<L> {
    game: GameVersion,
    land: L,
    pos: Vec3,
    updates: Vec<(BlockPos, u32)>,
    mining: Option<(BlockPos, f32)>,
    lost: bool,
    /// How often the feed looked for a column.
    looks: Cell<usize>,
}

impl<L: Land> Bot<L> {
    fn new(game: GameVersion, land: L, pos: [f64; 3]) -> Self {
        Bot {
            game,
            land,
            pos: Vec3::new(pos[0], pos[1], pos[2]),
            updates: Vec::new(),
            mining: None,
            lost: false,
            looks: Cell::new(0),
        }
    }
}

impl<L: Land> BotView for Bot<L> {
    fn tick(&self) -> u64 {
        7
    }
    fn version(&self) -> GameVersion {
        self.game
    }
    fn pose(&self) -> Pose {
        Pose {
            pos: self.pos,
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
        0
    }
    fn hotbar(&self, _: usize) -> Option<&Stack> {
        None
    }
    fn armor(&self, _: usize) -> Option<&Stack> {
        None
    }
    fn mining(&self) -> Option<(BlockPos, f32)> {
        self.mining
    }
    fn broken(&self) -> u64 {
        0
    }
    fn using_item(&self) -> bool {
        false
    }
    fn dimension(&self) -> &str {
        "here"
    }
    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        self.looks.set(self.looks.get() + 1);
        self.land.loaded(cx, cz)
    }
    fn loaded_columns(&self) -> Option<usize> {
        Some(self.land.count())
    }
    fn column_snapshot(&self, cx: i32, cz: i32) -> Option<ColumnSnapshot> {
        self.land.snapshot(cx, cz)
    }
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.land.raw([x, y, z])
    }
    fn block_entity_at(&self, x: i32, y: i32, z: i32) -> Option<&BlockEntity> {
        self.land.tile([x, y, z])
    }
    fn entities(&self) -> Option<&Entities> {
        None
    }
    fn block_updates(&self) -> &[(BlockPos, u32)] {
        &self.updates
    }
    fn raw(&self) -> &[RawInbound] {
        &[]
    }
    fn updates_lost(&self) -> bool {
        self.lost
    }
    fn joined(&self) -> bool {
        false
    }
    fn respawned(&self) -> bool {
        false
    }
    fn build_height(&self) -> Option<(i32, i32)> {
        self.land.height()
    }
}

fn feed(view_distance: i32) -> Feed {
    let cfg = FeedConfig {
        account: "Bot".into(),
        view_distance,
        unbudgeted: true,
        chat: crate::ChatLog::default(),
    };
    Feed::new(cfg, Arc::new(SkinStore::new(Vec::new())), 2)
}

/// The messages of a tick's reliable frame.
fn sent(f: &TickFrames) -> Vec<(u8, Vec<u8>)> {
    messages(f.reliable.as_deref().unwrap_or_default())
        .map(|m| m.map(|m| (m.ty, m.body.to_vec())).unwrap())
        .collect()
}

fn of(f: &TickFrames, ty: u8) -> Vec<Vec<u8>> {
    let of_type = sent(f).into_iter().filter(|m| m.0 == ty);
    of_type.map(|m| m.1).collect()
}

fn tiles(f: &TickFrames) -> Vec<(Pos, Option<Value>)> {
    of(f, p2::s::TILES)
        .iter()
        .flat_map(|b| p2::read_tiles(&mut Reader::new(b)).unwrap())
        .map(|(at, t)| (at, t.map(|t| serde_json::from_slice(&t).unwrap())))
        .collect()
}

/// The column as a page would get it now.
fn column(feed: &mut Feed, bot: &dyn BotView, cx: i32, cz: i32) -> p2::Column {
    decode(&encoded(feed, bot, cx, cz))
}

fn encoded(feed: &mut Feed, bot: &dyn BotView, cx: i32, cz: i32) -> Bytes {
    for _ in 0..2 {
        if let ColumnSlot::Ready(f) = feed.column(cx, cz) {
            return f;
        }
        for j in feed.take_jobs(bot) {
            feed.finish(j.encode());
        }
    }
    panic!("no column {cx} {cz}");
}

fn decode(frame: &[u8]) -> p2::Column {
    let m = messages(frame).next().unwrap().unwrap();
    assert_eq!((m.ty, m.body[8]), (p2::s::COLUMN, 1));
    p2::decode_column(&inflate(&m.body[9..])).unwrap()
}

fn inflate(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(b)
        .read_to_end(&mut out)
        .unwrap();
    out
}

// ---- 1.8.9 -------------------------------------------------------------------------------------

/// Columns (0..=2, 0) with stone at the bottom row and biome x at x.
fn old_land() -> ghast_world::v1_8::World {
    let config = WorldConfig::default()
        .with_biomes(true)
        .with_block_entities(true);
    let mut w = ghast_world::v1_8::World::new(config);
    for x in 0..=2 {
        let mut data = vec![0u8; 8192 + 2048 + 2048];
        data[..512].copy_from_slice(&[16, 0].repeat(256));
        data.extend((0..=255).map(|i| i % 16));
        w.apply_map_chunk(&cb::MapChunk {
            x,
            z: 0,
            ground_up: true,
            bit_map: 1,
            chunk_data: data.into(),
        })
        .unwrap();
    }
    w
}

const WALL_SIGN: u16 = 68 << 4 | 2;
const CHEST: u16 = 54 << 4 | 2;

fn old_bot() -> Bot<ghast_world::v1_8::World> {
    Bot::new(GameVersion::V1_8_9, old_land(), [24.5, 1.0, 8.5])
}

impl Bot<ghast_world::v1_8::World> {
    /// The server changes a block.
    fn set(&mut self, at: Pos, raw: u16) {
        let state = ghast_data::v1_8::BlockState::from_raw_vanilla(raw);
        assert!(self.land.set_block_state(at[0], at[1], at[2], state));
        let pos = BlockPos::new(at[0], at[1], at[2]);
        self.updates.push((pos, u32::from(raw)));
    }

    /// The server sends the text of a sign.
    fn write(&mut self, feed: &mut Feed, [x, y, z]: Pos, line: &str) {
        let p = cb::UpdateSign {
            location: BlockPos::new(x, y, z),
            text1: format!("\"{line}\"").as_str().into(),
            text2: "\"\"".into(),
            text3: "\"\"".into(),
            text4: "\"\"".into(),
        };
        self.land.apply_update_sign(&p);
        let body = ghast_protocol::codec::encode_to_bytes(&p).unwrap().freeze();
        assert!(feed.world_packet(cb::id::UPDATE_SIGN, &body, self));
    }

    fn tick_of(&mut self, feed: &mut Feed) -> TickFrames {
        let f = feed.tick(self);
        self.updates.clear();
        f
    }
}

fn sign(line: &str) -> Option<Value> {
    Some(json!({"kind": "sign", "front": {"lines": [line, "", "", ""]}}))
}

/// What a page is told when it comes or the world changes: revision, game and data set, then the
/// dimension, before anything with a position.
#[test]
fn a_session_begins_with_its_world() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    let hello = |f: &Feed| -> Value {
        let h = f.hello("fp");
        let m = messages(&h).next().unwrap().unwrap();
        serde_json::from_slice(m.body).unwrap()
    };
    let early = hello(&feed);
    assert_eq!(early["protocol"], 2);
    assert!(early.get("game").is_none() && early.get("assets").is_none());
    // seen before a page comes: its HELLO has it already
    feed.observe(&bot);
    let assets = json!({"id": "1.8.9", "manifest": "v2/1.8.9.json"});
    assert_eq!(hello(&feed)["assets"], assets);
    let first = bot.tick_of(&mut feed);
    assert_eq!(first.notices[0], Notice::Reset);
    let all = sent(&first);
    assert_eq!((all[0].0, all[1].0), (s::STATE, p2::s::WORLD));
    let state: Value = serde_json::from_slice(&all[0].1).unwrap();
    assert_eq!(
        (&state["game"], &state["assets"]),
        (&json!("1.8.9"), &assets)
    );
    assert!(state.get("worldMinY").is_none());
    let world: Value = serde_json::from_slice(&all[1].1).unwrap();
    assert_eq!(world["dimension"], "here");
    assert_eq!((&world["minY"], &world["height"]), (&json!(0), &json!(256)));
    // a page that comes later
    let snapshot = feed.snapshot();
    let types: Vec<u8> = messages(&snapshot).map(|m| m.unwrap().ty).collect();
    assert_eq!(types[..2], [s::STATE, p2::s::WORLD]);
}

#[test]
fn a_column_of_1_8_9() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    bot.tick_of(&mut feed);
    bot.set([17, 1, 3], WALL_SIGN);
    bot.set([18, 1, 3], CHEST);
    bot.write(&mut feed, [17, 1, 3], "hi");
    bot.tick_of(&mut feed);
    let c = column(&mut feed, &bot, 1, 0);
    assert_eq!((c.min_section, c.sections.len()), (0, 16));
    assert_eq!(c.sections[0][0], 1 << 4);
    assert_eq!(c.sections[0][256 + 3 * 16 + 1], WALL_SIGN);
    assert_eq!(c.sections[0][256 + 3 * 16 + 2], CHEST);
    assert!(c.sections[1..].iter().flatten().all(|&st| st == 0));
    assert_eq!(c.biomes, [(0..256).map(|i| i % 16).collect::<Vec<u16>>()]);
    assert_eq!(c.tiles.len(), 1);
    assert_eq!(c.tiles[0].0, [1, 1, 3]);
    let tile: Value = serde_json::from_slice(&c.tiles[0].1).unwrap();
    assert_eq!(Some(tile), sign("hi"));
}

/// Blocks, their tiles and block events of a tick, and that the encodings follow.
#[test]
fn changes_go_out_alone() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    let at = [17, 1, 3];
    bot.set(at, WALL_SIGN);
    bot.tick_of(&mut feed);
    let before = encoded(&mut feed, &bot, 1, 0);

    // a text: the tile, not the column
    bot.write(&mut feed, at, "hi");
    let f = bot.tick_of(&mut feed);
    assert_eq!(f.notices, []);
    assert_eq!(tiles(&f), [(at, sign("hi"))]);
    assert!(!feed.is_current(1, 0, &before), "a new page gets the text");
    assert_eq!(column(&mut feed, &bot, 1, 0).tiles.len(), 1);

    // another state of the sign keeps its text: the page dropped it with the block
    bot.set(at, WALL_SIGN + 1);
    let f = bot.tick_of(&mut feed);
    let kinds: Vec<u8> = sent(&f).iter().map(|m| m.0).collect();
    assert_eq!(kinds, [p2::s::BLOCKS2, p2::s::TILES]);
    assert_eq!(tiles(&f), [(at, sign("hi"))]);

    // blank again, and gone: nothing left to show
    bot.write(&mut feed, at, "");
    assert_eq!(tiles(&bot.tick_of(&mut feed)), [(at, None)]);
    bot.write(&mut feed, at, "bye");
    bot.set(at, 0);
    let f = bot.tick_of(&mut feed);
    assert_eq!(tiles(&f), [(at, None)]);
    let blocks = |f: &TickFrames| {
        let b = &of(f, p2::s::BLOCKS2)[0];
        p2::read_blocks(&mut Reader::new(b)).unwrap()
    };
    assert_eq!(blocks(&f), [(at, 0)]);

    // broken and set again within a tick: the state the page has, and no text any more
    bot.set(at, WALL_SIGN);
    bot.write(&mut feed, at, "old");
    assert_eq!(tiles(&bot.tick_of(&mut feed)), [(at, sign("old"))]);
    bot.set(at, 0);
    bot.set(at, WALL_SIGN);
    let f = bot.tick_of(&mut feed);
    assert_eq!(blocks(&f), [(at, WALL_SIGN)]);
    assert_eq!(tiles(&f), [(at, None)]);

    // a quiet tick says nothing about the world
    let f = bot.tick_of(&mut feed);
    assert!(sent(&f).iter().all(|m| m.0 < p2::s::WORLD), "{f:?}");
}

/// Who looks into a chest is a state, other block events happen once.
#[test]
fn lids_events_and_cracks() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    let (chest, note) = ([17, 1, 3], [18, 1, 3]);
    bot.set(chest, CHEST);
    bot.set(note, 25 << 4);
    bot.tick_of(&mut feed);
    let event = |bot: &Bot<_>, feed: &mut Feed, [x, y, z]: Pos, a: u8, b: u8| {
        let pos = BlockPos::new(x, y, z).pack(ghast_protocol::types::PositionLayout::Xyz);
        let mut body = pos.unwrap().to_be_bytes().to_vec();
        body.extend([a, b, 54]);
        assert!(feed.world_packet(cb::id::BLOCK_ACTION, &body.into(), bot));
    };
    event(&bot, &mut feed, chest, 1, 2);
    event(&bot, &mut feed, note, 3, 7);
    let f = bot.tick_of(&mut feed);
    let marks = |b: &[u8]| p2::read_marks(&mut Reader::new(b)).unwrap();
    assert_eq!(marks(&of(&f, p2::s::LIDS)[0]), [(chest, 2)]);
    let events = p2::read_block_events(&mut Reader::new(&of(&f, p2::s::BLOCKEVENT)[0]));
    assert_eq!(events.unwrap(), [(note, 3, 7)]);
    let snapshot = |feed: &mut Feed, ty: u8| {
        let all = feed.snapshot();
        messages(&all)
            .map(Result::unwrap)
            .filter(|m| m.ty == ty)
            .map(|m| m.body.to_vec())
            .collect::<Vec<_>>()
    };
    assert_eq!(marks(&snapshot(&mut feed, p2::s::LIDS)[0]), [(chest, 2)]);
    assert!(snapshot(&mut feed, p2::s::BLOCKEVENT).is_empty());
    event(&bot, &mut feed, chest, 1, 0);
    let f = bot.tick_of(&mut feed);
    assert_eq!(marks(&of(&f, p2::s::LIDS)[0]), [(chest, 0)]);
    assert!(snapshot(&mut feed, p2::s::LIDS).is_empty());

    bot.mining = Some((BlockPos::new(19, 0, 3), 0.55));
    let f = bot.tick_of(&mut feed);
    assert_eq!(marks(&of(&f, p2::s::CRACKS2)[0]), [([19, 0, 3], 4)]);
    assert!(of(&bot.tick_of(&mut feed), p2::s::CRACKS2).is_empty());
    bot.mining = None;
    assert_eq!(marks(&of(&bot.tick_of(&mut feed), p2::s::CRACKS2)[0]), []);
}

/// A bot in front of a player's head at (17, 1, 3), whose skin is `http://t/1`.
fn bot_and_head() -> Bot<ghast_world::v1_8::World> {
    // {"textures":{"SKIN":{"url":"http://t/1"}}}
    const TEXTURES: &str = "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90LzEifX19";
    let map = |l: Vec<(&str, Tag)>| {
        let l = l.into_iter().map(|(k, v)| (k.to_string(), v));
        Tag::Compound(Compound(l.collect()))
    };
    let value = map(vec![("Value", Tag::String(TEXTURES.into()))]);
    let textures = Tag::List(ghast_protocol::nbt::List {
        elem_type: 10,
        items: vec![value],
    });
    let owner = map(vec![("Properties", map(vec![("textures", textures)]))]);
    let nbt = ghast_protocol::nbt::NamedTag {
        name: String::new(),
        tag: map(vec![("SkullType", Tag::Byte(3)), ("Owner", owner)]),
    };
    let mut bot = old_bot();
    bot.set([17, 1, 3], 144 << 4 | 1);
    bot.land.apply_tile_entity_data(&cb::TileEntityData {
        location: BlockPos::new(17, 1, 3),
        action: 4,
        nbt_data: Some(ghast_protocol::nbt::RawNbt::from_named(&nbt).unwrap()),
    });
    bot
}

fn head(skin: Option<&str>) -> Option<Value> {
    let mut j = json!({"kind": "head", "type": "player", "rot": 0});
    if let Some(s) = skin {
        j["skin"] = s.into();
    }
    Some(j)
}

/// A head whose skin could not be downloaded is made again when it may be tried again.
#[test]
fn a_heads_skin_is_tried_again() {
    let (mut feed, mut bot, at) = (feed(2), bot_and_head(), [17, 1, 3]);
    assert_eq!(tiles(&bot.tick_of(&mut feed)), [(at, head(None))]);
    // (as if its download had just failed; the next one would do)
    feed.wait_for_heads([("http://t/1".to_string(), at)]);
    assert!(tiles(&bot.tick_of(&mut feed)).is_empty());
    let path = feed.skins.put("http://t/1", vec![1, 2, 3]);
    let mut told = Vec::new();
    for _ in 0..400 {
        told.extend(tiles(&bot.tick_of(&mut feed)));
    }
    assert_eq!(told, [(at, head(Some(&path)))]);

    // one far behind is not kept
    feed.wait_for_heads([("http://t/2".to_string(), at)]);
    bot.tick_of(&mut feed);
    assert_eq!(feed.head_fails.len(), 1);
    feed.center = Some((100, 0));
    feed.prune_far();
    assert!(feed.head_fails.is_empty());
}

/// A server can put any number of heads with one skin into the world: noting them again and again
/// must not hold the bot's tick up. (No look through all of them for each.)
#[test]
fn many_heads_with_one_skin() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    bot.tick_of(&mut feed);
    let start = std::time::Instant::now();
    for _ in 0..3 {
        let all = (0..200_000).map(|i| ("http://t/1".to_string(), [i & 511, 0, i >> 9]));
        feed.wait_for_heads(all);
        // (it failed at once: they go on to the other list)
        feed.poll_skins(None, &mut Vec::new());
    }
    assert_eq!(feed.head_fails["http://t/1"].len(), 200_000);
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(10), "{took:?}");
}

/// Lids go with the columns the bot no longer has, and come again with those it only left behind.
#[test]
fn lids_go_with_their_columns() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    let chest = [17, 1, 3];
    bot.set(chest, CHEST);
    bot.tick_of(&mut feed);
    let open = |bot: &Bot<_>, feed: &mut Feed| {
        let pos = BlockPos::new(17, 1, 3).pack(ghast_protocol::types::PositionLayout::Xyz);
        let mut body = pos.unwrap().to_be_bytes().to_vec();
        body.extend([1, 2, 54]);
        assert!(feed.world_packet(cb::id::BLOCK_ACTION, &body.into(), bot));
    };
    let lids = |f: &TickFrames| -> Vec<(Pos, u8)> {
        let all = of(f, p2::s::LIDS);
        all.iter()
            .flat_map(|b| p2::read_marks(&mut Reader::new(b)).unwrap())
            .collect()
    };
    open(&bot, &mut feed);
    assert_eq!(lids(&bot.tick_of(&mut feed)), [(chest, 2)]);
    // out of view (the page drops it with its column) and back
    bot.pos.x += 100.0;
    assert_eq!(lids(&bot.tick_of(&mut feed)), []);
    bot.pos.x -= 100.0;
    assert_eq!(lids(&bot.tick_of(&mut feed)), [(chest, 2)]);
    // the server takes the column away while the bot is elsewhere
    bot.pos.x += 100.0;
    bot.tick_of(&mut feed);
    let world = std::mem::replace(
        &mut bot.land,
        ghast_world::v1_8::World::new(WorldConfig::default()),
    );
    bot.tick_of(&mut feed);
    bot.land = world;
    bot.pos.x -= 100.0;
    assert_eq!(lids(&bot.tick_of(&mut feed)), []);
    assert!(feed.chests.is_empty());
    open(&bot, &mut feed);
    assert_eq!(lids(&bot.tick_of(&mut feed)), [(chest, 2)], "opened again");
}

/// A column whose encoding panics is as good as not loaded, until it changes; the others come.
#[test]
fn a_column_that_panics_is_left_out() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    bot.tick_of(&mut feed);
    assert!(matches!(feed.column(1, 0), ColumnSlot::Pending));
    let job = feed.take_jobs(&bot).pop().unwrap();
    assert!(feed.finish(job.broken().encode()), "pages go on");
    assert!(matches!(feed.column(1, 0), ColumnSlot::Missing));
    assert!(feed.take_jobs(&bot).is_empty(), "not again and again");
    encoded(&mut feed, &bot, 2, 0);
    bot.set([17, 5, 3], 1 << 4);
    bot.tick_of(&mut feed);
    encoded(&mut feed, &bot, 1, 0);

    // a column at the end of the numbers
    feed.column_dirty(i32::MIN, i32::MAX);
    feed.prune_far();
    assert!(!feed.versions.contains_key(&(i32::MIN, i32::MAX)));
    bot.pos.x = f64::from(i32::MAX) * 16.0;
    bot.pos.z = f64::NEG_INFINITY;
    bot.tick_of(&mut feed);
}

/// A skin that came is one reason to read the items again, not one for every tick (a bot that does
/// not track entities).
#[test]
fn items_are_read_again_once() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    bot.tick_of(&mut feed);
    feed.items_again = true;
    bot.tick_of(&mut feed);
    assert!(!feed.items_again);
}

/// A head whose skin arrives later: its tile again, not its column.
#[test]
fn a_heads_skin_comes_later() {
    let (mut feed, mut bot, at) = (feed(2), bot_and_head(), [17, 1, 3]);
    assert_eq!(tiles(&bot.tick_of(&mut feed)), [(at, head(None))]);
    let without = encoded(&mut feed, &bot, 1, 0);
    // (as if the download had begun: this store asks nobody)
    feed.wait_for_heads([("http://t/1".to_string(), at)]);
    let path = feed.skins.put("http://t/1", vec![1, 2, 3]);
    let f = bot.tick_of(&mut feed);
    assert_eq!(f.notices, []);
    assert_eq!(tiles(&f), [(at, head(Some(&path)))]);
    assert!(!feed.is_current(1, 0, &without));
    assert!(tiles(&bot.tick_of(&mut feed)).is_empty());
}

/// The feed looks through the columns when there is a reason to, and a column that left the
/// view and comes back is not encoded again.
#[test]
fn columns_are_looked_for_with_a_reason() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    let f = bot.tick_of(&mut feed);
    let changed = |f: &TickFrames| {
        let mut l: Vec<i32> = (f.notices.iter())
            .filter_map(|n| match n {
                Notice::ColumnChanged(x, 0) => Some(*x),
                Notice::Reset => None,
                n => panic!("{n:?}"),
            })
            .collect();
        l.sort_unstable();
        l
    };
    assert_eq!(changed(&f), [0, 1, 2]);
    let (first, second) = (
        encoded(&mut feed, &bot, 0, 0),
        encoded(&mut feed, &bot, 1, 0),
    );
    bot.looks.set(0);
    for _ in 0..12 {
        assert_eq!(bot.tick_of(&mut feed).notices, []);
    }
    assert_eq!(bot.looks.get(), 0, "nothing moved");

    // two columns on: 0 is out of view, then back
    bot.pos.x += 32.0;
    assert_eq!(changed(&bot.tick_of(&mut feed)), [0; 0]);
    assert!(bot.looks.get() > 0);
    assert!(!feed.has_column(0, 0) && feed.has_column(2, 0));
    bot.set([20, 5, 5], 1 << 4);
    bot.tick_of(&mut feed);
    bot.pos.x -= 32.0;
    let f = bot.tick_of(&mut feed);
    assert_eq!(changed(&f), [0, 1]);
    assert_eq!(encoded(&mut feed, &bot, 0, 0).as_ptr(), first.as_ptr());
    // (this one changed meanwhile)
    assert_ne!(encoded(&mut feed, &bot, 1, 0), second);

    // a packet for a column, and one lost
    let body = Bytes::from_static(&[0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0]);
    assert!(feed.world_packet(cb::id::MAP_CHUNK, &body, &bot));
    assert_eq!(changed(&bot.tick_of(&mut feed)), [0]);
    bot.lost = true;
    assert_eq!(changed(&bot.tick_of(&mut feed)), [0, 1, 2]);
    bot.lost = false;
    // the server took one away
    let gone = cb::MapChunk {
        x: 0,
        z: 0,
        ground_up: true,
        bit_map: 0,
        chunk_data: Bytes::new(),
    };
    bot.land.apply_map_chunk(&gone).unwrap();
    let f = bot.tick_of(&mut feed);
    assert_eq!(f.notices, [Notice::ColumnUnloaded(0, 0)]);
}

/// An encoding of the world before that is still under way is not the next world's column.
#[test]
fn an_old_encoding_does_not_pass() {
    let (mut feed, mut bot) = (feed(2), old_bot());
    bot.tick_of(&mut feed);
    assert!(matches!(feed.column(1, 0), ColumnSlot::Pending));
    let old = feed.take_jobs(&bot).pop().unwrap();
    let _ = feed.session_ended("over");
    bot.set([17, 9, 3], 5 << 4);
    bot.tick_of(&mut feed);
    assert!(matches!(feed.column(1, 0), ColumnSlot::Pending));
    let new = feed.take_jobs(&bot).pop().unwrap();
    assert!(!feed.finish(old.encode()));
    assert!(matches!(feed.column(1, 0), ColumnSlot::Pending));
    assert!(feed.finish(new.encode()));
    assert_eq!(
        column(&mut feed, &bot, 1, 0).sections[0][9 * 256 + 3 * 16 + 1],
        5 << 4
    );
}

/// A page that keeps what it gets.
#[derive(Clone, Default)]
struct Page(Arc<std::sync::Mutex<Vec<Bytes>>>);

impl crate::stream::Out for Page {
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

impl Page {
    fn take(&self) -> Vec<(u8, Vec<u8>)> {
        let all = std::mem::take(&mut *self.0.lock().unwrap()).concat();
        messages(&all)
            .map(|m| m.map(|m| (m.ty, m.body.to_vec())).unwrap())
            .collect()
    }
}

/// The columns a page holds after these messages, and the `UNLOAD`s among them.
fn held(all: &[(u8, Vec<u8>)]) -> (Vec<i32>, Vec<i32>) {
    let (mut held, mut gone) = (std::collections::BTreeSet::new(), Vec::new());
    for (ty, body) in all {
        let cx = || i32::from_le_bytes(body[..4].try_into().unwrap());
        match *ty {
            s::RESET => held.clear(),
            p2::s::COLUMN => {
                held.insert(cx());
            }
            s::UNLOAD => {
                assert!(held.remove(&cx()), "{} was not there", cx());
                gone.push(cx());
            }
            _ => {}
        }
    }
    gone.sort_unstable();
    (held.into_iter().collect(), gone)
}

/// A column the server sent again stays with the page until its new encoding comes, and goes when it
/// falls out of view before that. So in a page, a recording and a segment of the dash cam.
#[test]
fn a_column_sent_again_is_not_forgotten() {
    let dir = std::env::temp_dir().join(format!("ghast-held-{}", std::process::id()));
    let viewer = crate::Viewer::new(crate::ViewerConfig::new("Bot").view_distance(2));
    let hub = viewer.hub();
    let jobs = hub.hold_jobs();
    let mut bot = old_bot();
    let page = Page::default();
    hub.add_revision(2, Box::new(page.clone()), "fp", 1 << 20, true);
    let mut file = crate::record::FeedRecorder::start_revision(&viewer, &dir, 2);
    let mut segment = crate::record::FeedRecorder::in_memory(&viewer, &dir);
    let mut all = Vec::new();
    let mut run = |bot: &Bot<_>, encode: bool| {
        // (a tick asks for the columns, the next one may be the first that has them)
        for _ in 0..if encode { 4 } else { 1 } {
            hub.tick(bot);
            if encode {
                for (feed, j) in jobs.try_iter() {
                    hub.finish(feed, j.encode());
                }
            }
        }
        all.extend(page.take());
        held(&all)
    };
    let none: Vec<i32> = Vec::new();
    assert_eq!(run(&bot, true), (vec![0, 1, 2], none.clone()));
    // all of them again: it has the old ones meanwhile
    bot.lost = true;
    assert_eq!(run(&bot, false), (vec![0, 1, 2], none.clone()));
    bot.lost = false;
    assert_eq!(run(&bot, true), (vec![0, 1, 2], none));
    // and again, and two columns on before they are encoded
    bot.lost = true;
    run(&bot, false);
    bot.lost = false;
    bot.pos.x += 32.0;
    assert_eq!(run(&bot, false), (vec![2], vec![0, 1]));
    assert_eq!(run(&bot, true), (vec![2], vec![0, 1]));
    // once more, and the server takes it away before
    bot.lost = true;
    run(&bot, false);
    bot.lost = false;
    let gone = cb::MapChunk {
        x: 2,
        z: 0,
        ground_up: true,
        bit_map: 0,
        chunk_data: Bytes::new(),
    };
    bot.land.apply_map_chunk(&gone).unwrap();
    assert_eq!(run(&bot, true), (vec![], vec![0, 1, 2]));
    bot.pos.x -= 32.0;
    let end = (vec![0, 1], vec![0, 1, 2]);
    assert_eq!(run(&bot, true), end);

    segment.spill(None);
    for rec in [&mut file, &mut segment] {
        let name = rec.stop().name;
        let frames = crate::record::read_recording(&dir.join(format!("{name}.rec"))).unwrap();
        let all: Vec<_> = (frames.iter())
            .flat_map(|(_, f)| messages(f).map(|m| m.map(|m| (m.ty, m.body.to_vec())).unwrap()))
            .collect();
        assert_eq!(held(&all), end, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pages of both revisions side by side, each with its own; the mark once all columns are there;
/// and a recording of revision 2 with a page that plays it.
#[tokio::test]
async fn both_revisions_live_and_recorded() {
    let dir = std::env::temp_dir().join(format!("ghast-revisions-{}", std::process::id()));
    let config = crate::ViewerConfig::new("Bot").view_distance(2);
    let viewer = crate::Viewer::new_inline(config);
    let hub = viewer.hub();
    let mut bot = old_bot();
    let mut rec = crate::record::FeedRecorder::start_revision(&viewer, &dir, 2);
    let (old, new) = (Page::default(), Page::default());
    let ids = [
        hub.add(Box::new(old.clone()), "fp", 1 << 20, true),
        hub.add_revision(2, Box::new(new.clone()), "fp", 1 << 20, true),
    ];
    for _ in 0..3 {
        hub.tick(&bot);
    }
    let count = |all: &[(u8, Vec<u8>)], ty: u8| all.iter().filter(|m| m.0 == ty).count();
    let (a, b) = (old.take(), new.take());
    assert_eq!((count(&a, s::CHUNK), count(&b, p2::s::COLUMN)), (3, 3));
    assert!(a.iter().all(|m| m.0 < p2::s::WORLD));
    assert!(count(&b, s::CHUNK) == 0 && count(&b, p2::s::WORLD) == 1);
    let done = b.iter().position(|m| m.0 == p2::s::COLUMNS_DONE).unwrap();
    assert_eq!(b[done].1, [3, 0]);
    assert!(b[done..].iter().all(|m| m.0 != p2::s::COLUMN));
    bot.set([17, 0, 3], 0);
    hub.tick(&bot);
    bot.updates.clear();
    let (a, b) = (old.take(), new.take());
    assert_eq!((count(&a, s::BLOCKS), count(&b, p2::s::BLOCKS2)), (1, 1));
    // the old page leaves: its feed rests, the other goes on
    hub.remove(ids[0], true);
    hub.tick(&bot);
    assert!(old.take().is_empty());
    hub.remove(ids[1], true);
    let meta = rec.stop();
    assert!(!hub.active());

    let file = dir.join(format!("{}.rec", meta.name));
    let page = Page::default();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let replay =
        crate::replay::ReplayStream::new(Box::new(page.clone()), meta, file, "fp", 0.0, 1.0);
    let run = tokio::spawn(replay.run(rx));
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    tx.send(crate::replay::ReplayCmd::Close).unwrap();
    run.await.unwrap();
    let got = page.take();
    let hello: Value = serde_json::from_slice(&got[0].1).unwrap();
    assert_eq!((got[0].0, &hello["protocol"]), (s::HELLO, &json!(2)));
    assert_eq!(
        (&hello["game"], &hello["viewDistance"]),
        (&json!("1.8.9"), &json!(2))
    );
    assert_eq!(hello["assets"]["manifest"], "v2/1.8.9.json");
    assert!(hello["replay"]["duration"].is_f64());
    assert_eq!(count(&got, p2::s::COLUMN), 3);
    assert_eq!(count(&got, p2::s::BLOCKS2), 1);
    assert_eq!(count(&got, p2::s::COLUMNS_DONE), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
