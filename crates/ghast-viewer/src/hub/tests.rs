//! Streams that end or fall behind, panics, and the layers the bot's program draws.

use std::cell::Cell;
use std::sync::atomic::AtomicUsize;

use bytes::Bytes;
use ghast_client::{GameVersion, Health, Pose, RawInbound, Vec3};
use ghast_entity::Entities;
use ghast_inventory::Stack;
use ghast_protocol::BlockPos;
use ghast_protocol::v1_8::play::clientbound as cb;
use ghast_world::{ColumnSnapshot, WorldConfig};
use serde_json::{Value, json};

use super::*;
use crate::protocol::{messages, s};
use crate::protocol2::{self as p2, channel, s as s2};
use crate::{Layer, Viewer, ViewerConfig};

/// A bot at (8, 1, 8) of a world with the columns 0 and 1 0: stone at the bottom.
struct Bot {
    land: ghast_world::v1_8::World,
    updates: Vec<(BlockPos, u32)>,
    dimension: &'static str,
    joined: bool,
    /// Reading the pose panics.
    broken: Cell<bool>,
    /// How often the pose was read.
    reads: Cell<usize>,
}

impl Bot {
    fn new() -> Self {
        let mut land = ghast_world::v1_8::World::new(WorldConfig::default());
        for x in 0..2 {
            let mut data = vec![0u8; 8192 + 2048 + 2048 + 256];
            data[..512].copy_from_slice(&[16, 0].repeat(256));
            land.apply_map_chunk(&cb::MapChunk {
                x,
                z: 0,
                ground_up: true,
                bit_map: 1,
                chunk_data: data.into(),
            })
            .unwrap();
        }
        Bot {
            land,
            updates: Vec::new(),
            dimension: "0",
            joined: false,
            broken: Cell::new(false),
            reads: Cell::new(0),
        }
    }

    /// A tick in which the server sets blocks to dirt.
    fn dig(&mut self, hub: &Hub, blocks: &[[i32; 3]]) {
        for &[x, y, z] in blocks {
            let dirt = ghast_data::v1_8::BlockState::from_raw_vanilla(3 << 4);
            assert!(self.land.set_block_state(x, y, z, dirt));
            self.updates.push((BlockPos::new(x, y, z), 3 << 4));
        }
        hub.tick(self);
        self.updates.clear();
    }
}

impl BotView for Bot {
    fn tick(&self) -> u64 {
        0
    }
    fn version(&self) -> GameVersion {
        GameVersion::V1_8_9
    }
    fn pose(&self) -> Pose {
        self.reads.set(self.reads.get() + 1);
        assert!(!self.broken.get(), "a test's pose");
        Pose {
            pos: Vec3::new(8.5, 1.0, 8.5),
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
        None
    }
    fn broken(&self) -> u64 {
        0
    }
    fn using_item(&self) -> bool {
        false
    }
    fn dimension(&self) -> &str {
        self.dimension
    }
    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        self.land.is_column_loaded(cx, cz)
    }
    fn column_snapshot(&self, cx: i32, cz: i32) -> Option<ColumnSnapshot> {
        self.land.column_snapshot(cx, cz)
    }
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.land.block_state(x, y, z).map(|s| u32::from(s.raw()))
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
    fn joined(&self) -> bool {
        self.joined
    }
    fn respawned(&self) -> bool {
        self.dimension != "0"
    }
}

/// A page whose connection takes as much as the test says.
#[derive(Clone, Default)]
struct Page {
    got: Arc<Mutex<Vec<Bytes>>>,
    waiting: Arc<AtomicUsize>,
    ended: Arc<AtomicBool>,
}

impl Out for Page {
    fn send(&mut self, frame: Bytes) -> bool {
        if self.is_open() {
            self.got.lock().unwrap().push(frame);
        }
        self.is_open()
    }
    fn buffered(&self) -> usize {
        self.waiting.load(Ordering::Relaxed)
    }
    fn is_open(&self) -> bool {
        !self.ended.load(Ordering::Relaxed)
    }
    fn terminate(&mut self) {
        self.ended.store(true, Ordering::Relaxed);
    }
}

impl Page {
    fn open(hub: &Hub, revision: u32, window: u64) -> (Self, StreamId) {
        let page = Page::default();
        let id = hub.add_revision(revision, Box::new(page.clone()), "fp", window, true);
        (page, id)
    }

    fn wait(&self, bytes: usize) {
        self.waiting.store(bytes, Ordering::Relaxed);
    }

    fn ended(&self) -> bool {
        self.ended.load(Ordering::Relaxed)
    }

    fn take(&self) -> Vec<(u8, Vec<u8>)> {
        let all = std::mem::take(&mut *self.got.lock().unwrap()).concat();
        messages(&all)
            .map(|m| m.map(|m| (m.ty, m.body.to_vec())).unwrap())
            .collect()
    }

    /// The payloads of the `DRAW`s since the last look.
    fn drawn(&self) -> Vec<Value> {
        let all = self.take().into_iter().filter(|m| m.0 == s2::DRAW);
        all.map(|m| serde_json::from_slice(&m.1).unwrap()).collect()
    }
}

fn viewer() -> Viewer {
    Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2))
}

const WINDOW: u64 = 1 << 20;
const MB: usize = 1 << 20;

fn count(all: &[(u8, Vec<u8>)], ty: u8) -> usize {
    all.iter().filter(|m| m.0 == ty).count()
}

/// The block at (17, 0, 3) in the last `COLUMN` of 1 0.
fn block_in(all: &[(u8, Vec<u8>)]) -> u16 {
    use std::io::Read as _;
    let of = |m: &&(u8, Vec<u8>)| m.0 == s2::COLUMN && m.1[..4] == [1, 0, 0, 0];
    let body = &all.iter().rev().find(of).unwrap().1;
    let mut out = Vec::new();
    let mut inflate = flate2::read::DeflateDecoder::new(&body[9..]);
    inflate.read_to_end(&mut out).unwrap();
    p2::decode_column(&out).unwrap().sections[0][3 * 16 + 1]
}

/// A recording that is full ends by itself, but its owner still holds it: nothing is made for it.
#[test]
fn a_stream_that_ended_costs_nothing() {
    let (viewer, mut bot) = (viewer(), Bot::new());
    let hub = viewer.hub();
    let (page, id) = Page::open(hub, 2, u64::MAX);
    hub.tick(&bot);
    assert!(hub.active() && hub.wanted() == channel::ALL);
    page.ended.store(true, Ordering::Relaxed);
    hub.tick(&bot);
    assert!(!hub.active() && hub.wanted() == 0);
    assert_eq!((hub.streams(), viewer.status().viewers), (1, 1));
    page.take();
    let reads = bot.reads.get();
    for _ in 0..10 {
        bot.dig(hub, &[[17, 0, 3]]);
    }
    assert_eq!(bot.reads.get(), reads);
    // another one starts anew beside it
    let (other, _) = Page::open(hub, 2, WINDOW);
    hub.tick(&bot);
    assert_eq!(count(&other.take(), s2::COLUMN), 2);
    hub.remove(id, true);
    assert!(hub.active());
    assert!(page.take().is_empty());
}

/// A panic ends the pages, not the bot; they come back to a viewer that works.
#[test]
fn a_panic_stays_in_the_viewer() {
    let (viewer, bot) = (viewer(), Bot::new());
    let hub = viewer.hub();
    viewer.set_status("mining", "");
    let (page, id) = Page::open(hub, 2, WINDOW);
    hub.tick(&bot);
    bot.broken.set(true);
    hub.tick(&bot);
    assert!(page.ended() && !hub.active());
    assert!(viewer.status().in_game, "the bot plays on");
    hub.remove(id, true);
    assert_eq!(viewer.status().viewers, 0);
    bot.broken.set(false);
    let (page, _) = Page::open(hub, 2, WINDOW);
    let state: Value = serde_json::from_slice(&page.take()[1].1).unwrap();
    assert_eq!(state["status"], "mining");
    assert_eq!(state["inGame"], true);
    for _ in 0..=REST {
        hub.tick(&bot);
        assert!(viewer.status().in_game);
    }
    let got = page.take();
    assert_eq!((count(&got, s2::WORLD), count(&got, s2::COLUMN)), (1, 2));
    assert!(!page.ended());
}

/// A page that connects again and again does not make the viewer panic in every tick.
#[test]
fn a_panic_is_not_repeated_for_ever() {
    let (viewer, bot) = (viewer(), Bot::new());
    let hub = viewer.hub();
    bot.broken.set(true);
    let (mut page, mut id) = Page::open(hub, 2, WINDOW);
    for _ in 0..12_000 {
        if page.ended() {
            hub.remove(id, true);
            (page, id) = Page::open(hub, 2, WINDOW);
        }
        hub.tick(&bot);
    }
    let panics = bot.reads.get();
    assert!((5..=12).contains(&panics), "{panics}");
    // once it was well for a while the next one is the first again
    bot.broken.set(false);
    for _ in 0..MOST_REST + CALM {
        hub.tick(&bot);
    }
    assert_eq!(hub.lock().falls, 0);
}

/// A page far behind gets nothing more until it has read what it has, and then everything as it is.
#[test]
fn a_page_behind_gets_a_new_snapshot() {
    let (viewer, mut bot) = (viewer(), Bot::new());
    let hub = viewer.hub();
    let (page, id) = Page::open(hub, 2, WINDOW);
    let (old, _) = Page::open(hub, 1, WINDOW);
    let (recording, _) = Page::open(hub, 2, u64::MAX);
    hub.tick(&bot);
    hub.want(id, 0);
    for p in [&page, &old, &recording] {
        p.take();
        p.wait(MB / 2);
    }
    viewer.draw("path", Layer::new().line([[0, 1, 0], [1, 1, 0]]));
    bot.dig(hub, &[[17, 0, 3]]);
    let got = page.take();
    assert_eq!((count(&got, s2::BLOCKS2), count(&got, s2::DRAW)), (1, 1));
    for p in [&page, &old, &recording] {
        p.wait(2 * MB);
    }
    viewer.erase("path");
    viewer.draw("goal", Layer::new().block([1, 2, 3]));
    for x in 0..8 {
        bot.dig(hub, &[[17, 0, 3], [x, 0, 5]]);
        hub.alive(id);
        hub.ack(id, 1e9);
    }
    assert!(page.take().is_empty() && !page.ended());
    assert_eq!(count(&recording.take(), s2::BLOCKS2), 9);
    assert_eq!(count(&old.take(), s::BLOCKS), 9);

    // (still more than it may have)
    page.wait(MB / 2);
    bot.dig(hub, &[]);
    assert!(page.take().is_empty());
    page.wait(0);
    bot.dig(hub, &[[2, 0, 9]]);
    let got = page.take();
    assert_eq!(got[0].0, s::RESET);
    let order: Vec<u8> = got.iter().map(|m| m.0).collect();
    assert_eq!(order[1..3], [s::STATE, s2::WORLD]);
    let each = [s::RESET, s2::COLUMN, s2::BLOCKS2, s2::COLUMNS_DONE];
    // (the columns come with the change)
    assert_eq!(each.map(|ty| count(&got, ty)), [1, 2, 0, 1], "{order:?}");
    assert_eq!(block_in(&got), 3 << 4);
    assert_eq!(count(&got, s2::CHAT), 0, "it wants no panels");
    let draw = got.iter().find(|m| m.0 == s2::DRAW).unwrap();
    let draw: Value = serde_json::from_slice(&draw.1).unwrap();
    let boxes = json!({"boxes": [1.0, 2.0, 3.0, 2.0, 3.0, 4.0]});
    assert_eq!(draw, json!({"clear": true, "layers": {"goal": boxes}}));
    let kept = [&recording, &old].map(|p| count(&p.take(), s::RESET));
    assert_eq!(kept, [0, 0]);
    // and on as ever
    bot.dig(hub, &[[3, 0, 9]]);
    let got = page.take();
    assert_eq!((count(&got, s2::BLOCKS2), count(&got, s::RESET)), (1, 0));

    // channels it asks for while it is behind come with the snapshot
    page.wait(2 * MB);
    bot.dig(hub, &[]);
    hub.want(id, channel::ALL);
    bot.dig(hub, &[]);
    page.wait(0);
    bot.dig(hub, &[]);
    let got = page.take();
    assert_eq!((count(&got, s2::CHAT), count(&got, s2::TEAMS)), (1, 1));

    // the bot leaves the game meanwhile: no ticks, but the page's pings
    page.wait(2 * MB);
    bot.dig(hub, &[]);
    hub.session_ended("bye");
    page.wait(0);
    assert!(page.take().is_empty());
    hub.alive(id);
    let got = page.take();
    assert_eq!((got[0].0, got[1].0, got.len()), (s::RESET, s::STATE, 2));
    let state: Value = serde_json::from_slice(&got[1].1).unwrap();
    assert_eq!(state["message"], "bye");
}

/// One that never catches up is cut off, also when nothing more waits for it.
#[test]
fn a_page_that_stays_behind_is_cut_off() {
    let (viewer, mut bot) = (viewer(), Bot::new());
    let hub = viewer.hub();
    let (page, id) = Page::open(hub, 2, WINDOW);
    hub.tick(&bot);
    page.wait(2 * MB);
    bot.dig(hub, &[]);
    let since = |secs| {
        let past = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(secs));
        hub.lock().page(id).unwrap().0.behind = Some(past.unwrap());
    };
    since(140);
    bot.dig(hub, &[]);
    assert!(!page.ended());
    since(151);
    bot.dig(hub, &[]);
    assert!(page.ended());
}

/// A snapshot as large as the limit does not make a page start over for ever.
#[test]
fn a_large_snapshot_is_not_behind() {
    let (viewer, mut bot) = (viewer(), Bot::new());
    let hub = viewer.hub();
    let points: Vec<[f64; 3]> = (0..4096).map(|i| [f64::from(i) + 0.123; 3]).collect();
    for i in 0..16 {
        viewer.draw(&i.to_string(), Layer::new().line(points.clone()));
    }
    // (a feed that runs has the layers)
    let (_first, _) = Page::open(hub, 2, WINDOW);
    hub.tick(&bot);
    let (page, _) = Page::open(hub, 2, WINDOW);
    let size: usize = page.take().iter().map(|m| m.1.len() + 5).sum();
    assert!(size > MB, "{size}");
    page.wait(size);
    bot.dig(hub, &[[2, 0, 9]]);
    assert_eq!(count(&page.take(), s2::BLOCKS2), 1);
    page.wait(size + MB + 1);
    bot.dig(hub, &[[3, 0, 9]]);
    assert!(page.take().is_empty());
}

/// What the program draws: only what changed, everything for a page that comes later, and nothing
/// of the world before.
#[test]
fn layers_are_drawn() {
    let (viewer, mut bot) = (viewer(), Bot::new());
    let hub = viewer.hub();
    let mark = |text: &str| Layer::new().mark([1.0, 2.0, 3.0], text);
    let row = |text: &str| json!({"marks": [{"at": [1.0, 2.0, 3.0], "text": text}]});
    let (page, _) = Page::open(hub, 2, WINDOW);
    let (old, _) = Page::open(hub, 1, WINDOW);
    hub.tick(&bot);
    assert!(page.drawn().is_empty(), "it draws nothing");
    viewer.draw("a", mark("1"));
    viewer.draw("b", mark("2"));
    assert!(page.drawn().is_empty(), "with the next tick");
    hub.tick(&bot);
    let both = json!({"clear": true, "layers": {"a": row("1"), "b": row("2")}});
    assert_eq!(page.drawn(), std::slice::from_ref(&both));
    viewer.draw("a", mark("1"));
    hub.tick(&bot);
    assert!(page.drawn().is_empty(), "the same");
    let (late, late_id) = Page::open(hub, 2, WINDOW);
    assert_eq!(late.drawn(), [both]);
    viewer.draw("a", mark("3"));
    viewer.erase("b");
    hub.tick(&bot);
    let patch = json!({"layers": {"a": row("3"), "b": null}});
    assert_eq!(
        (page.drawn(), late.drawn()),
        (vec![patch.clone()], vec![patch])
    );
    hub.remove(late_id, true);

    // through a portal: the behaviour draws in the new world before the viewer sees it
    bot.dimension = "-1";
    viewer.draw("c", mark("4"));
    hub.tick(&bot);
    let got = page.take();
    let reset = got.iter().position(|m| m.0 == s::RESET).unwrap();
    let draw = got.iter().position(|m| m.0 == s2::DRAW).unwrap();
    assert!(reset < draw);
    let told: Value = serde_json::from_slice(&got[draw].1).unwrap();
    assert_eq!(told, json!({"clear": true, "layers": {"c": row("4")}}));
    viewer.erase_all();
    hub.tick(&bot);
    assert_eq!(page.drawn(), [json!({"layers": {"c": null}})]);
    let (late, _) = Page::open(hub, 2, WINDOW);
    assert!(late.drawn().is_empty());

    // the end of the session; what is drawn before the next one waits for it
    viewer.draw("d", mark("5"));
    hub.tick(&bot);
    hub.session_ended("bye");
    page.take();
    viewer.draw("e", mark("6"));
    assert!(page.drawn().is_empty());
    bot.joined = true;
    hub.tick(&bot);
    assert_eq!(
        page.drawn(),
        [json!({"clear": true, "layers": {"e": row("6")}})]
    );
    assert_eq!(count(&old.take(), s2::DRAW), 0, "revision 1 has none");
}

/// A large layer that changes in every tick is told twice a second, its last state always. A small
/// one beside it is told at once, and so is that a layer is gone.
#[test]
fn a_large_layer_is_told_less_often() {
    let (viewer, bot) = (viewer(), Bot::new());
    let hub = viewer.hub();
    let (page, _) = Page::open(hub, 2, WINDOW);
    hub.tick(&bot);
    page.take();
    let large = |i: usize| Layer::new().line((0..300).map(|x| [x, 0, 0])).done(i);
    let small = |i: usize| Layer::new().line((0..200).map(|x| [x, 0, 0])).done(i);
    let mut told = [0, 0];
    let mut last = json!(null);
    let mut count = |page: &Page| {
        for d in page.drawn() {
            for (n, name) in told.iter_mut().zip(["large", "small"]) {
                *n += usize::from(!d["layers"][name].is_null());
            }
            if !d["layers"]["large"].is_null() {
                last = d["layers"]["large"]["done"].clone();
            }
        }
        (told, last.clone())
    };
    for i in 1..=95 {
        viewer.draw("large", large(i));
        viewer.draw("small", small(i));
        hub.tick(&bot);
        if i == 1 {
            assert_eq!(count(&page), ([1, 1], json!(1)), "the first at once");
        }
    }
    let (n, _) = count(&page);
    assert_eq!(n, [10, 95]);
    // a page that comes now has what the others have, and the rest with them
    let (late, _) = Page::open(hub, 2, WINDOW);
    assert_eq!(late.drawn()[0]["layers"]["large"]["done"], 91);
    for _ in 0..10 {
        hub.tick(&bot);
    }
    assert_eq!(count(&page), ([11, 95], json!(95)));
    assert_eq!(late.drawn()[0]["layers"]["large"]["done"], 95);

    // taken away and drawn again in every tick: not more often either
    let before = page.got.lock().unwrap().len();
    for i in 0..20 {
        viewer.erase("large");
        hub.tick(&bot);
        viewer.draw("large", large(i));
        hub.tick(&bot);
    }
    assert!(page.got.lock().unwrap().len() > before);
    let (n, _) = count(&page);
    assert!(n[0] <= 11 + 5, "{n:?}");
    viewer.draw("large", large(1));
    (0..10).for_each(|_| hub.tick(&bot));
    page.take();
    viewer.erase("large");
    hub.tick(&bot);
    assert_eq!(page.drawn(), [json!({"layers": {"large": null}})]);
}

/// A walk of 1000 steps at a sprint: a page gets little for it (all of it twice a second would be 40
/// KB/s), the last thing it is told is right, and a bot that stands on its way sends nothing.
#[cfg(feature = "plugin")]
#[test]
fn a_long_walk_costs_little() {
    use crate::walk::{Look, Shown};
    const STEPS: usize = 1000;
    let (viewer, bot) = (viewer(), Bot::new());
    let hub = viewer.hub();
    let (page, _) = Page::open(hub, 2, WINDOW);
    hub.tick(&bot);
    page.take();
    let at = |i: usize| [-1234.5 + i as f64, 64.0, 5678.5 + (i / 3) as f64];
    let points: Vec<[f64; 3]> = (0..STEPS).map(at).collect();
    let mut shown = Shown::default();
    let mut tick = |done| {
        let look = Look {
            points: &points,
            done,
            goals: &[[-235, 64, 6011]],
            partial: false,
            planning: false,
            paused: false,
        };
        shown.show(&hub.board, Some(&look));
        hub.tick(&bot);
    };
    let (mut ticks, mut bytes, mut most) = (0, 0, 0);
    let mut told = json!(null);
    // (5.6 blocks a second)
    while ticks * 28 / 100 < STEPS {
        tick(1 + ticks * 28 / 100);
        ticks += 1;
        for (_, m) in page.take().iter().filter(|m| m.0 == s2::DRAW) {
            bytes += m.len();
            most = most.max(m.len());
            let v: Value = serde_json::from_slice(m).unwrap();
            if !v["layers"]["ghast:walk"].is_null() {
                told = v["layers"]["ghast:walk"].clone();
            }
        }
    }
    let rate = bytes * 20 / ticks;
    println!("{bytes} bytes in {ticks} ticks ({rate} a second), the largest message {most}");
    assert!(rate < 3000 && most < 8000);
    (0..10).for_each(|_| tick(STEPS));
    if let Some(v) = page.drawn().last() {
        told = v["layers"]["ghast:walk"].clone();
    }
    assert_eq!(told["done"], told["line"].as_array().unwrap().len() / 3);
    assert_eq!(told["marks"][0]["text"], "goal, 0 steps");
    (0..100).for_each(|_| tick(STEPS));
    assert!(page.drawn().is_empty(), "nothing changed");
}

/// `HELLO` names the page the server serves.
#[test]
fn hello_names_the_build() {
    let viewer = viewer();
    let hello = |revision| -> Value {
        let (page, _) = Page::open(viewer.hub(), revision, WINDOW);
        let first = page.take().swap_remove(0);
        assert_eq!(first.0, s::HELLO);
        serde_json::from_slice(&first.1).unwrap()
    };
    let build = hello(2)["build"].as_str().unwrap().to_string();
    let served = crate::assets::Assets::embedded();
    assert!(served.page().contains(&format!("build: '{build}'")));
    assert!(hello(1).get("build").is_none());
}
