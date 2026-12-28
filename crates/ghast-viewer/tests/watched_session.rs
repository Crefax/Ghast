//! What a watched bot asks the client for: the interests for every entity tracking mode, and real
//! 1.8 sessions against a small in-process server where a page opens and closes. The server sends
//! its one mob, with a helmet and a sword, once: a tracker that restarts never sees it again.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use ghast_client::connect::TargetAddr;
use ghast_client::{
    Account, Behavior, Client, GameVersion, Interests, SessionEnd, TickContext, TickView,
};
use ghast_protocol::defs::p47::types::Vec3i16;
use ghast_protocol::types::ByteString;
use ghast_protocol::types::slot::legacy::{ItemStack, Slot};
use ghast_protocol::v1_8::login;
use ghast_protocol::v1_8::play::clientbound as cb;
use ghast_protocol::{FrameDecoder, FrameEncoder, Packet, RawPacket};
use ghast_viewer::protocol::{Reader, messages, read_looks, s};
use ghast_viewer::protocol2::channel;
use ghast_viewer::stream::Out;
use ghast_viewer::{ChatLog, EntityTracking, PanelTracking, Viewer, ViewerConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const MODES: [EntityTracking; 3] = [
    EntityTracking::Always,
    EntityTracking::WhileWatched,
    EntityTracking::Off,
];

const PAGE: Interests = Interests::ENTITIES
    .union(Interests::PLAYER_LIST)
    .union(Interests::PLAYER_SKINS)
    .union(Interests::ENTITY_EQUIPMENT)
    .union(Interests::ENTITY_DETAILS);

const PANELS: Interests = Interests::TEAMS
    .union(Interests::SCOREBOARD)
    .union(Interests::HUD);

/// (Without panels and chat: they have a test of their own.)
fn viewer(mode: EntityTracking) -> Viewer {
    let cfg = ViewerConfig::new("Bot").view_distance(2).entities(mode);
    Viewer::new_inline(cfg.panels(PanelTracking::Off).chat(ChatLog::Off))
}

/// A page that keeps what it receives.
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
    /// `(type, body)` of every message received so far, then cleared.
    fn take(&self) -> Vec<(u8, Vec<u8>)> {
        let frames = std::mem::take(&mut *self.0.lock().unwrap());
        frames
            .iter()
            .flat_map(|f| {
                messages(f)
                    .map(|m| m.map(|m| (m.ty, m.body.to_vec())).unwrap())
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

/// A behaviour that only asks.
struct Asks(Interests);

impl Behavior for Asks {
    fn interests(&self) -> Interests {
        self.0
    }
    fn tick(&mut self, _: &mut TickContext<'_>) {}
}

#[test]
fn interests_for_every_mode() {
    let tracks = [
        Interests::ENTITIES,
        Interests::ENTITY_TRACKING,
        Interests::ENTITIES | Interests::ENTITY_EVENTS,
    ];
    // groups that say nothing without tracking do not turn it on
    let others = [
        Interests::NONE,
        Interests::CHAT,
        Interests::CHAT | Interests::ENTITY_EVENTS,
    ];
    for mode in MODES {
        for inner in tracks.into_iter().chain(others) {
            let v = viewer(mode);
            let bot = v.watch(Asks(inner));
            let idle = bot.interests();
            let page = v
                .hub()
                .add(Box::new(Capture::default()), "fp", 1 << 20, true);
            let watched = bot.interests();
            v.hub().remove(page, true);
            assert_eq!(bot.interests(), idle, "{mode:?} {inner:?}: as before");

            let (when_idle, when_watched) = match mode {
                EntityTracking::Always => (PAGE, PAGE),
                EntityTracking::WhileWatched if tracks.contains(&inner) => (PAGE, PAGE),
                EntityTracking::WhileWatched => (Interests::NONE, PAGE),
                _ => (Interests::NONE, Interests::NONE),
            };
            assert_eq!(idle, inner | when_idle, "{mode:?} {inner:?} idle");
            assert_eq!(
                watched,
                inner | when_watched | Interests::BLOCK_UPDATES,
                "{mode:?} {inner:?} watched"
            );
        }
    }
}

/// Teams, scoreboard, HUD and chat, by the options and by what the page wants.
#[test]
fn interests_of_panels_and_chat() {
    for panels in [
        PanelTracking::Always,
        PanelTracking::WhileWatched,
        PanelTracking::Off,
    ] {
        for chat in [ChatLog::Always, ChatLog::WhileWatched, ChatLog::Off] {
            let cfg = ViewerConfig::new("Bot").entities(EntityTracking::Off);
            let v = Viewer::new_inline(cfg.panels(panels).chat(chat));
            let bot = v.watch(Asks(Interests::NONE));
            let want = |shown: bool| {
                let on = |always: bool, watched: bool, i| {
                    if always || (watched && shown) {
                        i
                    } else {
                        Interests::NONE
                    }
                };
                on(
                    panels == PanelTracking::Always,
                    panels == PanelTracking::WhileWatched,
                    PANELS,
                ) | on(
                    chat == ChatLog::Always,
                    chat == ChatLog::WhileWatched,
                    Interests::CHAT,
                )
            };
            let what = format!("{panels:?} {chat:?}");
            assert_eq!(bot.interests(), want(false), "{what}: nobody");
            let out = Box::new(Capture::default());
            let page = v.hub().add_revision(2, out, "fp", 1 << 20, true);
            let watched = Interests::BLOCK_UPDATES;
            assert_eq!(bot.interests(), want(true) | watched, "{what}: a page");
            // the page shows no panels
            v.hub().want(page, channel::HUD | channel::FX);
            assert_eq!(bot.interests(), want(false) | watched, "{what}: hidden");
            v.hub().want(page, channel::ALL);
            assert_eq!(bot.interests(), want(true) | watched, "{what}: shown");
            v.hub().remove(page, true);
            assert_eq!(bot.interests(), want(false), "{what}: nobody again");
        }
    }
}

/// Particle packets are read only for a page that wants them.
#[test]
fn packets_of_particles() {
    for on in [true, false] {
        let v = Viewer::new_inline(ViewerConfig::new("Bot").particles(on));
        let bot = v.watch(Asks(Interests::NONE));
        let reads = || {
            let raw = bot.raw_packets(GameVersion::V1_8_9);
            raw.contains(&cb::id::WORLD_PARTICLES)
        };
        assert!(!reads(), "nobody watches");
        let out = Box::new(Capture::default());
        let page = v.hub().add_revision(2, out, "fp", 1 << 20, true);
        assert_eq!(reads(), on);
        v.hub().want(page, channel::HUD);
        assert!(!reads(), "not wanted");
    }
}

// ---- real sessions -------------------------------------------------------------------------

const ZOMBIE: i32 = 100;
const HELMET: i16 = 306;
const SWORD: i16 = 267;

/// Opens and closes a page and notes what the behaviour knows of the zombie on every tick.
struct Guard {
    interests: Interests,
    viewer: Viewer,
    page: Capture,
    stream: Option<u64>,
    /// Ticks since the session began.
    ticks: u32,
    /// The tick the zombie was first known at.
    met: Option<u32>,
    /// Per tick after that: the zombie is known, and wears its helmet.
    known: Vec<(bool, bool)>,
    /// Per tick: a tracker runs, and a page is open.
    tracker: Vec<(bool, bool)>,
}

impl Guard {
    fn new(interests: Interests, viewer: &Viewer) -> Self {
        Guard {
            interests,
            viewer: viewer.clone(),
            page: Capture::default(),
            stream: None,
            ticks: 0,
            met: None,
            known: Vec::new(),
            tracker: Vec::new(),
        }
    }

    fn toggle_page(&mut self) {
        let hub = self.viewer.hub();
        match self.stream.take() {
            Some(id) => {
                hub.remove(id, true);
            }
            None => {
                self.stream = Some(hub.add(Box::new(self.page.clone()), "fp", 1 << 20, true));
            }
        }
    }
}

impl Behavior for Guard {
    fn interests(&self) -> Interests {
        self.interests
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        self.ticks += 1;
        let zombie = ctx.entities().and_then(|e| e.get(ZOMBIE));
        if self.met.is_none() && zombie.is_some() {
            self.met = Some(self.ticks);
        }
        if self.met.is_some() {
            let helmet = zombie.and_then(|z| z.equipment(4));
            self.known.push((
                zombie.is_some(),
                helmet.is_some_and(|h| h.id == i32::from(HELMET)),
            ));
        }
        // the page opens, closes and opens again; without a tracker of its own the behaviour
        // never meets the zombie and counts from the start
        let since = self.ticks - self.met.unwrap_or(0);
        match since {
            10 | 20 | 30 => self.toggle_page(),
            40 => ctx.disconnect("done"),
            _ => {}
        }
    }

    fn after_tick(&mut self, view: &TickView<'_>) {
        self.tracker
            .push((view.entities().is_some(), self.stream.is_some()));
    }
}

struct Conn {
    stream: TcpStream,
    dec: FrameDecoder,
    enc: FrameEncoder,
}

impl Conn {
    async fn recv(&mut self) -> Option<RawPacket> {
        loop {
            if let Some(p) = self.dec.next_packet().unwrap() {
                return Some(p);
            }
            let mut buf = [0u8; 4096];
            let n = self.stream.read(&mut buf).await.ok()?;
            if n == 0 {
                return None;
            }
            self.dec.push(&buf[..n]);
        }
    }

    async fn send<P: Packet>(&mut self, p: &P) {
        self.enc
            .write_raw(&RawPacket::from_packet(p).unwrap())
            .unwrap();
        let out = self.enc.take();
        let _ = self.stream.write_all(&out).await;
    }
}

/// One section (y 48–63) with a stone top layer: the spawn at y = 64 stands on it.
fn chunk(x: i32, z: i32) -> cb::MapChunk {
    let mut d = Vec::with_capacity(12_544);
    for i in 0..4096 {
        let state: u16 = if i >> 8 == 15 { 1 << 4 } else { 0 };
        d.extend_from_slice(&state.to_le_bytes());
    }
    d.extend(std::iter::repeat_n(0u8, 2048));
    d.extend(std::iter::repeat_n(0xffu8, 2048));
    d.extend(std::iter::repeat_n(1u8, 256));
    cb::MapChunk {
        x,
        z,
        ground_up: true,
        bit_map: 1 << 3,
        chunk_data: d.into(),
    }
}

fn equipment(slot: i16, id: i16) -> cb::EntityEquipment {
    cb::EntityEquipment {
        entity_id: ZOMBIE,
        slot,
        item: Slot(Some(ItemStack {
            id,
            count: 1,
            damage: 0,
            nbt: None,
        })),
    }
}

async fn serve(l: TcpListener) {
    let (stream, _) = l.accept().await.unwrap();
    let mut c = Conn {
        stream,
        dec: FrameDecoder::new(),
        enc: FrameEncoder::new(),
    };
    c.recv().await.expect("the handshake");
    c.recv().await.expect("the login start");
    c.send(&login::clientbound::Success {
        uuid: ByteString::from("00000000-0000-3000-8000-000000000001"),
        username: ByteString::from("Bot"),
    })
    .await;
    c.send(&cb::Login {
        entity_id: 42,
        game_mode: 0,
        dimension: 0,
        difficulty: 1,
        max_players: 20,
        level_type: ByteString::from("default"),
        reduced_debug_info: false,
    })
    .await;
    c.send(&chunk(0, 0)).await;
    c.send(&cb::SpawnEntityLiving {
        entity_id: ZOMBIE,
        r#type: 54,
        x: 12 * 32,
        y: 64 * 32,
        z: 12 * 32,
        yaw: 0,
        pitch: 0,
        head_pitch: 0,
        velocity: Vec3i16 { x: 0, y: 0, z: 0 },
        metadata: Vec::new(),
    })
    .await;
    c.send(&equipment(0, SWORD)).await;
    c.send(&equipment(4, HELMET)).await;
    c.send(&cb::Position {
        x: 8.5,
        y: 64.0,
        z: 8.5,
        yaw: 0.0,
        pitch: 0.0,
        flags: 0,
    })
    .await;
    // reads until the client disconnects, and keeps it from calling the server silent
    let mut beat = tokio::time::interval(Duration::from_millis(250));
    let mut keep_alive_id = 0;
    loop {
        tokio::select! {
            p = c.recv() => if p.is_none() { break },
            _ = beat.tick() => {
                keep_alive_id += 1;
                c.send(&cb::KeepAlive { keep_alive_id }).await;
            }
        }
    }
}

/// One session of a watched [`Guard`]: what it noted and what its page received.
async fn session(mode: EntityTracking, interests: Interests) -> (Guard, Vec<(u8, Vec<u8>)>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    let client = Client::new(addr, GameVersion::V1_8_9, Account::offline("Bot").unwrap())
        .world_config(ghast_viewer::world_config())
        .read_timeout(Duration::from_secs(5))
        .login_timeout(Duration::from_secs(5));
    let v = viewer(mode);
    let mut bot = v.watch(Guard::new(interests, &v));
    let run = async { tokio::join!(client.run(&mut bot), serve(l)).0 };
    let end = tokio::time::timeout(Duration::from_secs(30), run)
        .await
        .expect("the session timed out");
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
    let guard = bot.into_inner();
    let page = guard.page.take();
    (guard, page)
}

/// The zombie's spawns on the page (the held item) and the armour it was last shown with.
fn zombie_on_page(page: &[(u8, Vec<u8>)]) -> (Vec<u16>, Vec<(u8, u16)>) {
    let mut held = Vec::new();
    let mut armour = Vec::new();
    for (ty, body) in page {
        let mut r = Reader::new(body);
        match *ty {
            s::SPAWN => {
                let id = r.u32().unwrap();
                r.u8().unwrap();
                r.str().unwrap();
                r.str().unwrap();
                r.take(3 * 8 + 3 * 4 + 2 * 4).unwrap();
                if id == ZOMBIE as u32 {
                    held.push(r.u16().unwrap());
                }
            }
            s::LOOKS => {
                let (id, looks) = read_looks(&mut r).unwrap();
                if id == ZOMBIE as u32 {
                    armour = looks.armour.iter().map(|a| (a.0, a.1)).collect();
                }
            }
            _ => {}
        }
    }
    (held, armour)
}

/// Opening and closing a page never restarts the tracker of a behaviour that tracks entities, and
/// the page shows what the mob wears and holds both times it opens.
#[tokio::test]
async fn a_page_keeps_the_behaviours_entities() {
    let mut cases = Vec::new();
    for mode in [EntityTracking::WhileWatched, EntityTracking::Always] {
        for inner in [
            Interests::ENTITIES,
            Interests::ENTITY_TRACKING,
            Interests::ENTITIES | Interests::ENTITY_EVENTS,
        ] {
            cases.push((mode, inner));
        }
    }
    // side by side: each one runs for two seconds
    let runs = cases.iter().map(|&(mode, inner)| session(mode, inner));
    let done = futures_util::future::join_all(runs).await;
    for ((mode, inner), (guard, page)) in cases.iter().zip(done) {
        let what = format!("{mode:?} {inner:?}");
        assert_eq!(guard.known.len(), 41, "{what}");
        assert!(guard.known.iter().all(|k| k.0), "{what}: {:?}", guard.known);
        assert!(guard.known[1..].iter().all(|k| k.1), "{what}: its helmet");
        let (held, armour) = zombie_on_page(&page);
        assert_eq!(held, [SWORD as u16; 2], "{what}: once per opening");
        assert_eq!(armour, [(4, HELMET as u16)], "{what}");
    }
}

/// What a page is told of the walks of a ghast-ext bot: with the viewer as its plugin, switched off
/// there, and around it with `show_walks`.
#[cfg(feature = "plugin")]
#[tokio::test]
async fn a_page_shows_the_walk() {
    use ghast_ext::Ext;
    use ghast_ext::pathfinder::Goal;
    use ghast_viewer::Layer;
    use ghast_viewer::protocol2::s as s2;
    use serde_json::Value;

    async fn drawn(walks: bool, plugin: bool) -> Vec<Value> {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = TargetAddr::from(l.local_addr().unwrap());
        let client = Client::new(addr, GameVersion::V1_8_9, Account::offline("Bot").unwrap());
        let v = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2).walks(walks));
        let page = Capture::default();
        let out = Box::new(page.clone());
        v.hub().add_revision(2, out, "fp", 1 << 20, true);
        let screen = v.clone();
        let ext = Ext::new(move |bot| {
            let screen = screen.clone();
            async move {
                screen.draw("mine", Layer::new());
                bot.wait_ticks(10).await;
                bot.goto(Goal::Block([2, 64, 2])).await?;
                screen.erase_all();
                bot.wait_ticks(5).await;
                Ok(())
            }
        });
        let run = async {
            if plugin {
                let mut bot = ext.plugin(v.clone());
                tokio::join!(client.run(&mut bot), serve(l)).0
            } else {
                v.show_walks(&ext.bot());
                let mut bot = v.watch(ext);
                tokio::join!(client.run(&mut bot), serve(l)).0
            }
        };
        let end = tokio::time::timeout(Duration::from_secs(30), run).await;
        assert!(matches!(end, Ok(Ok(SessionEnd::Quit(_)))), "{end:?}");
        let all = page.take().into_iter().filter(|m| m.0 == s2::DRAW);
        all.map(|m| serde_json::from_slice(&m.1).unwrap()).collect()
    }

    let (plugin, off, around) =
        tokio::join!(drawn(true, true), drawn(false, true), drawn(true, false));
    let of = |all: &[Value], name: &str| -> Vec<Value> {
        let rows = all.iter().filter_map(|d| d["layers"].get(name));
        rows.cloned().collect()
    };
    for all in [&plugin, &around] {
        let walk = of(all, "ghast:walk");
        let line = walk.iter().find_map(|w| w["line"].as_array()).unwrap();
        assert_eq!(line[..3], [8.5, 64.0, 8.5].map(Value::from));
        assert_eq!(line[line.len() - 3..], [2.5, 64.0, 2.5].map(Value::from));
        let done: Vec<u64> = walk.iter().filter_map(|w| w["done"].as_u64()).collect();
        assert!(done.len() > 1 && done.is_sorted(), "{done:?}");
        let goal = of(all, "ghast:goal");
        assert_eq!(goal.len(), 2, "{goal:?}");
        assert_eq!(goal[0]["boxes"][0], 2.0);
        assert!(goal[1].is_null() && walk.last().unwrap().is_null(), "gone");
    }
    assert_eq!(of(&off, "mine").len(), 2, "{off:?}");
    assert!(of(&off, "ghast:walk").is_empty());
}

/// Without a behaviour that tracks entities, `WhileWatched` tracks only while a page is open.
#[tokio::test]
async fn while_watched_costs_nothing_unwatched() {
    let (guard, _) = session(EntityTracking::WhileWatched, Interests::NONE).await;
    assert_eq!(guard.met, None, "the zombie came before the page");
    // the interests are read after a tick: the change shows on the next one
    let mut before = false;
    for (i, &(tracker, open)) in guard.tracker.iter().enumerate() {
        assert_eq!(tracker, before, "tick {i}");
        before = open;
    }
    assert!(guard.tracker.iter().any(|t| t.0), "a page was open");
}

/// `Off` leaves the behaviour's own tracking as it is: no equipment, no restart.
#[tokio::test]
async fn off_adds_nothing() {
    let (guard, _) = session(EntityTracking::Off, Interests::ENTITIES).await;
    assert_eq!(guard.known.len(), 41);
    assert!(guard.known.iter().all(|k| *k == (true, false)));
    let (guard, _) = session(EntityTracking::Off, Interests::NONE).await;
    assert!(guard.tracker.iter().all(|t| !t.0));
}
