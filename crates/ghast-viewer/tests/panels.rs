//! The bot's panels on the wire (revision 2) out of a real 1.8.9 session against a small
//! in-process server: every panel is filled, then changed. A page that watches from the beginning,
//! one that comes at the end and one that did without the panels for a while hold the same.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use ghast_client::connect::TargetAddr;
use ghast_client::{Account, Behavior, Client, GameVersion, SessionEnd, TickContext};
use ghast_protocol::nbt::{Compound, List, NamedTag, RawNbt, Tag};
use ghast_protocol::types::ByteString;
use ghast_protocol::types::slot::legacy::{ItemStack, Slot};
use ghast_protocol::v1_8::login;
use ghast_protocol::v1_8::play::clientbound as cb;
use ghast_protocol::{FrameDecoder, FrameEncoder, Packet, RawPacket};
use ghast_viewer::protocol::{Reader, messages};
use ghast_viewer::protocol2::{self as p2, Status, channel, s};
use ghast_viewer::replay::{ReplayCmd, ReplayStream};
use ghast_viewer::stream::Out;
use ghast_viewer::{ChatLog, FeedRecorder, PanelTracking, Viewer, ViewerConfig};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// ---- the page ----------------------------------------------------------------------------------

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

/// What a page holds of the panels after these frames, and how many messages each took.
#[derive(Debug, Default, PartialEq)]
struct Panels {
    patched: BTreeMap<u8, Value>,
    last: BTreeMap<u8, Value>,
    status: Option<Status>,
    chat: Vec<Value>,
}

fn fold(frames: &Capture) -> (Panels, BTreeMap<u8, usize>) {
    let (mut p, mut count) = (Panels::default(), BTreeMap::new());
    for f in frames.0.lock().unwrap().iter() {
        for m in messages(f).map(Result::unwrap) {
            *count.entry(m.ty).or_default() += 1;
            let json = || -> Value { serde_json::from_slice(m.body).unwrap() };
            match m.ty {
                s::META => {}
                s::STATUS => p.status = Some(Status::read(&mut Reader::new(m.body)).unwrap()),
                s::TITLE | s::ACTIONBAR => {
                    p.last.insert(m.ty, json());
                }
                s::CHAT => p2::merge_chat(&mut p.chat, json()),
                ty => {
                    if let Some(tables) = p2::tables(ty) {
                        p2::merge(p.patched.entry(ty).or_default(), json(), tables);
                    }
                }
            }
        }
    }
    (p, count)
}

// ---- the bot -----------------------------------------------------------------------------------

struct Watched {
    viewer: Viewer,
    first: Capture,
    late: Capture,
    without: (u64, Capture),
    tick: u32,
}

impl Behavior for Watched {
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        self.tick += 1;
        let hub = self.viewer.hub();
        match self.tick {
            // (the server is done after two seconds)
            60 => hub.want(self.without.0, channel::ALL),
            65 => {
                hub.add_revision(2, Box::new(self.late.clone()), "fp", 1 << 20, true);
            }
            75 => ctx.disconnect("done"),
            _ => {}
        }
    }
}

// ---- the server --------------------------------------------------------------------------------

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

const ME: i32 = 42;
const EVE: i32 = 43;

fn b(s: &str) -> ByteString {
    ByteString::from(s)
}

fn stack(id: i16, count: i8, damage: i16, nbt: Option<RawNbt>) -> Slot {
    Slot(Some(ItemStack {
        id,
        count,
        damage,
        nbt,
    }))
}

fn map(l: Vec<(&str, Tag)>) -> Tag {
    Tag::Compound(Compound(
        l.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}

fn many(items: Vec<Tag>) -> Tag {
    let elem_type = items.first().map_or(0, Tag::type_id);
    Tag::List(List { elem_type, items })
}

/// A sword with a name, lore and sharpness 5.
fn sword() -> Slot {
    let text = |s: &str| Tag::String(s.into());
    let tag = map(vec![
        (
            "display",
            map(vec![
                ("Name", text("§cFang")),
                ("Lore", many(vec![text("sharp"), text("§7old")])),
            ]),
        ),
        (
            "ench",
            many(vec![map(vec![
                ("id", Tag::Short(16)),
                ("lvl", Tag::Short(5)),
            ])]),
        ),
    ]);
    let root = NamedTag {
        name: String::new(),
        tag,
    };
    stack(276, 1, 100, Some(RawNbt::from_named(&root).unwrap()))
}

fn inventory(held: Slot) -> cb::WindowItems {
    let mut items = vec![Slot(None); 45];
    items[36] = held;
    // dyed boots
    let tag = map(vec![("display", map(vec![("color", Tag::Int(0x12_3456))]))]);
    let root = NamedTag {
        name: String::new(),
        tag,
    };
    items[8] = stack(301, 1, 0, Some(RawNbt::from_named(&root).unwrap()));
    cb::WindowItems {
        window_id: 0,
        items,
    }
}

fn title(action: i32, text: Option<&str>, times: Option<[i32; 3]>) -> cb::Title {
    cb::Title {
        action,
        text: text.map(b),
        fade_in: times.map(|t| t[0]),
        stay: times.map(|t| t[1]),
        fade_out: times.map(|t| t[2]),
    }
}

fn score(objective: &str, owner: &str, value: i32) -> cb::ScoreboardScore {
    cb::ScoreboardScore {
        item_name: b(owner),
        action: 0,
        score_name: b(objective),
        value: Some(value),
    }
}

/// `player_info`: adds a player, or says its ping.
fn listed(uuid: u8, name: &str, ping: i32, add: bool) -> RawPacket {
    let mut body = vec![if add { 0 } else { 2 }, 1];
    body.extend([uuid; 16]);
    if add {
        body.push(name.len() as u8);
        body.extend(name.as_bytes());
        // no properties, creative
        body.extend([0, 1]);
    }
    assert!((0..128).contains(&ping));
    body.push(ping as u8);
    if add {
        body.push(0);
    }
    RawPacket {
        id: cb::id::PLAYER_INFO,
        body: body.into(),
    }
}

async fn fill(c: &mut Conn) {
    c.send(&cb::Experience {
        experience_bar: 0.5,
        level: 300,
        total_experience: 1000,
    })
    .await;
    c.send(&cb::UpdateHealth {
        health: 13.5,
        food: 17,
        food_saturation: 2.0,
    })
    .await;
    // (32767: one that does not end)
    for (effect_id, duration) in [(1, 600), (16, 900), (8, 32767), (12, 32766)] {
        c.send(&cb::EntityEffect {
            entity_id: ME,
            effect_id,
            amplifier: 1,
            duration,
            hide_particles: false,
        })
        .await;
    }
    c.send(&inventory(sword())).await;
    c.send_raw(&listed(7, "Eve", 42, true)).await;
    c.send_raw(&listed(8, "Bot", 1, true)).await;
    c.send(&cb::ScoreboardTeam {
        team: b("red"),
        mode: 0,
        name: Some(b("Red")),
        prefix: Some(b("§c[R] ")),
        suffix: Some(b("")),
        friendly_fire: Some(1),
        name_tag_visibility: Some(b("never")),
        color: Some(12),
        players: Some(vec![b("Eve"), b("Nobody")]),
    })
    .await;
    for (name, text, place) in [
        ("side", "§eKills", 1),
        ("hp", "Health", 0),
        ("below", "HP", 2),
    ] {
        c.send(&cb::ScoreboardObjective {
            name: b(name),
            action: 0,
            display_text: Some(b(text)),
            r#type: Some(b(if name == "hp" { "hearts" } else { "integer" })),
        })
        .await;
        c.send(&cb::ScoreboardDisplayObjective {
            position: place,
            name: b(name),
        })
        .await;
    }
    for (objective, owner, value) in [
        ("side", "Eve", 3),
        ("side", "§aTotal", 9),
        ("hp", "Eve", 18),
        ("hp", "Nobody", 1),
        ("below", "Bot", 20),
    ] {
        c.send(&score(objective, owner, value)).await;
    }
    c.send(&cb::PlayerlistHeader {
        header: b(r#"{"text":"Welcome"}"#),
        footer: b(r#"{"text":"Bye"}"#),
    })
    .await;
    c.send(&title(2, None, Some([5, 200, 10]))).await;
    c.send(&title(1, Some(r#"{"text":"below"}"#), None)).await;
    c.send(&title(0, Some(r#"{"text":"Round 1","bold":true}"#), None))
        .await;
    for (message, position) in [
        (r#"{"text":"hello","color":"red"}"#, 0),
        (r#"{"translate":"chat.type.text","with":["Eve","hi"]}"#, 1),
        (r#"{"text":"over the hotbar"}"#, 2),
    ] {
        c.send(&cb::Chat {
            message: b(message),
            position,
        })
        .await;
    }
    c.send(&cb::OpenWindow {
        window_id: 3,
        inventory_type: b("minecraft:chest"),
        window_title: b(r#"{"text":"Loot"}"#),
        slot_count: 27,
        entity_id: None,
    })
    .await;
    let mut items = vec![Slot(None); 63];
    items[4] = stack(264, 5, 0, None);
    items[54] = sword();
    c.send(&cb::WindowItems {
        window_id: 3,
        items,
    })
    .await;
}

async fn change(c: &mut Conn) {
    // one slot of the window, one score, a longer ping, another line of chat
    c.send(&cb::SetSlot {
        window_id: 3,
        slot: 5,
        item: stack(1, 64, 3, None),
    })
    .await;
    c.send(&score("side", "Eve", 12)).await;
    c.send_raw(&listed(7, "Eve", 100, false)).await;
    c.send(&cb::Chat {
        message: b(r#"{"text":"bye"}"#),
        position: 0,
    })
    .await;
    c.send(&cb::RemoveEntityEffect {
        entity_id: ME,
        effect_id: 16,
    })
    .await;
}

impl Conn {
    async fn send_raw(&mut self, p: &RawPacket) {
        self.enc.write_raw(p).unwrap();
        let out = self.enc.take();
        let _ = self.stream.write_all(&out).await;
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
        uuid: b("00000000-0000-3000-8000-000000000001"),
        username: b("Bot"),
    })
    .await;
    c.send(&cb::Login {
        entity_id: ME,
        game_mode: 0,
        dimension: 0,
        difficulty: 1,
        max_players: 20,
        level_type: b("default"),
        reduced_debug_info: false,
    })
    .await;
    // one section with a stone top layer: the spawn at y = 64 stands on it
    let mut d = Vec::with_capacity(12_544);
    for i in 0..4096 {
        let state: u16 = if i >> 8 == 15 { 1 << 4 } else { 0 };
        d.extend_from_slice(&state.to_le_bytes());
    }
    d.extend([0u8; 2048]);
    d.extend([0xffu8; 2048]);
    d.extend([1u8; 256]);
    c.send(&cb::MapChunk {
        x: 0,
        z: 0,
        ground_up: true,
        bit_map: 1 << 3,
        chunk_data: d.into(),
    })
    .await;
    c.send(&cb::Position {
        x: 8.5,
        y: 64.0,
        z: 8.5,
        yaw: 0.0,
        pitch: 0.0,
        flags: 0,
    })
    .await;
    fill(&mut c).await;
    // reads until the client disconnects, and keeps it from calling the server silent
    let mut beat = tokio::time::interval(Duration::from_millis(250));
    let mut keep_alive_id = 0;
    loop {
        tokio::select! {
            p = c.recv() => if p.is_none() { break },
            _ = beat.tick() => {
                keep_alive_id += 1;
                c.send(&cb::KeepAlive { keep_alive_id }).await;
                if keep_alive_id == 7 {
                    change(&mut c).await;
                }
            }
        }
    }
}

async fn session(viewer: Viewer, without: u32) -> [Capture; 3] {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    let client = Client::new(addr, GameVersion::V1_8_9, Account::offline("Bot").unwrap())
        .world_config(viewer.world_config())
        .read_timeout(Duration::from_secs(5))
        .login_timeout(Duration::from_secs(5));
    let captures: [Capture; 3] = Default::default();
    let [first, late, some] = &captures;
    let hub = viewer.hub();
    hub.add_revision(2, Box::new(first.clone()), "fp", 1 << 20, true);
    let id = hub.add_revision(2, Box::new(some.clone()), "fp", 1 << 20, true);
    hub.want(id, without);
    let mut bot = viewer.watch(Watched {
        viewer: viewer.clone(),
        first: first.clone(),
        late: late.clone(),
        without: (id, some.clone()),
        tick: 0,
    });
    let run = async { tokio::join!(client.run(&mut bot), serve(l)).0 };
    let end = tokio::time::timeout(Duration::from_secs(30), run)
        .await
        .expect("the session timed out");
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
    let watched = bot.into_inner();
    [watched.first, watched.late, watched.without.1]
}

#[tokio::test]
async fn panels_of_a_session() {
    let viewer = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2));
    let [first, late, without] = session(viewer, channel::FX).await;
    let (page, count) = fold(&first);
    let status = page.status.unwrap();
    assert_eq!((status.health, status.food), (13.5, 17));
    assert_eq!((status.xp_level, status.xp_progress), (300, 0.5));
    // leather boots
    assert_eq!(
        (status.max_health, status.armour, status.air),
        (20.0, 1, 300)
    );

    let sword = json!({
        "id": "minecraft:diamond_sword", "damage": 100, "max": 1561, "rarity": 2, "glint": true,
        "ench": [["minecraft:sharpness", 5]], "name": "§cFang", "lore": ["sharp", "§7old"],
    });
    let inventory = &page.patched[&s::INVENTORY2];
    assert_eq!(inventory["held"], 0);
    assert_eq!(inventory["slots"]["36"], sword);
    assert_eq!(inventory["slots"]["8"]["dye"], 0x12_3456);
    let window = &page.patched[&s::WINDOW];
    assert_eq!((&window["id"], &window["size"]), (&json!(3), &json!(63)));
    assert_eq!(window["kind"], "minecraft:generic_9x3");
    assert_eq!(window["title"], json!({"text": "Loot"}));
    let diamonds = json!({"id": "minecraft:diamond", "count": 5});
    let granite = json!({"id": "minecraft:stone", "count": 64, "damage": 3});
    let slots = json!({"4": diamonds, "5": granite, "54": sword});
    assert_eq!(window["slots"], slots);
    let effects = page.patched[&s::EFFECTS]["effects"].as_object().unwrap();
    let (speed, jump, fire) = (
        &effects["minecraft:speed"],
        &effects["minecraft:jump_boost"],
        &effects["minecraft:fire_resistance"],
    );
    assert_eq!(effects.len(), 3);
    assert_eq!(speed["amp"], 1);
    assert!(speed["until"].as_u64().unwrap() >= 600);
    assert!(fire["until"].as_u64().unwrap() >= 32766);
    assert_eq!(jump, &json!({"amp": 1}), "it does not end");

    let tab = &page.patched[&s::TABLIST];
    let eve = "07070707-0707-0707-0707-070707070707";
    let row = json!({"name": "Eve", "bars": 5, "mode": 1});
    assert_eq!(tab["players"][eve], row);
    assert_eq!(tab["players"].as_object().unwrap().len(), 2);
    assert_eq!(tab["header"], json!({"text": "Welcome"}));
    // only the teams of who is there
    let teams = &page.patched[&s::TEAMS];
    assert_eq!(teams["members"], json!({"Eve": "red"}));
    let red = json!({"prefix": "§c[R] ", "color": "red", "nametag": "never"});
    assert_eq!(teams["teams"], json!({ "red": red }));
    let scores = &page.patched[&s::SCORES];
    let lines = json!([
        {"text": "§c[R] Eve", "score": "12"},
        {"text": "§aTotal", "score": "9"},
    ]);
    assert_eq!(
        scores["sidebar"],
        json!({"title": "§eKills", "lines": lines})
    );
    assert_eq!(
        (&scores["list"], &scores["listHearts"]),
        (&json!({"Eve": 18}), &json!(true))
    );
    assert_eq!(
        (&scores["below"], &scores["belowTitle"]),
        (&json!({"Bot": 20}), &json!("HP"))
    );

    let title = &page.last[&s::TITLE];
    assert_eq!(title["title"], json!({"text": "Round 1", "bold": true}));
    assert_eq!(title["subtitle"], json!({"text": "below"}));
    assert_eq!(
        (&title["fadeIn"], &title["stay"], &title["fadeOut"]),
        (&json!(5), &json!(200), &json!(10))
    );
    let chat: Vec<&Value> = page.chat.iter().map(|l| &l["text"]).collect();
    assert_eq!(chat.len(), 3, "{chat:?}: not the one over the hotbar");
    assert_eq!(
        (chat[0]["color"].as_str(), &chat[2]["text"]),
        (Some("red"), &json!("bye"))
    );

    // changes only: the first state, what `fill` makes of it over a tick or two, one change
    for (ty, most) in [
        (s::INVENTORY2, 3),
        (s::WINDOW, 5),
        (s::EFFECTS, 4),
        (s::TABLIST, 5),
        (s::TEAMS, 3),
        (s::SCORES, 5),
        (s::TITLE, 4),
        (s::CHAT, 4),
        (s::STATUS, 6),
    ] {
        assert!(count[&ty] <= most, "{ty}: {} messages", count[&ty]);
    }

    let (at_the_end, _) = fold(&late);
    let (after_a_break, counted) = fold(&without);
    // (the page without panels kept the world)
    assert!(counted.contains_key(&s::WORLD));
    assert_eq!(at_the_end, page, "a late page");
    assert_eq!(after_a_break, page, "a page that wanted them late");
    // the action bar has gone by itself: its last word is `null` for everybody
    assert_eq!(page.last[&s::ACTIONBAR], Value::Null);
}

/// What a page holds of the panels in a recording of the session, wherever it jumps to: at each
/// point what a page held that watched it live.
#[tokio::test]
async fn panels_of_a_recording() {
    let dir = std::env::temp_dir().join(format!("ghast-panels-{}", std::process::id()));
    let viewer = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2));
    let mut rec = FeedRecorder::start(&viewer, &dir);
    let [live, ..] = session(viewer, channel::ALL).await;
    let meta = rec.stop();
    let file = dir.join(format!("{}.rec", meta.name));
    let frames = ghast_viewer::record::read_recording(&file).unwrap();
    let end = f64::from(frames.last().unwrap().0);

    // played straight on, it is the live stream
    let at = |ms: f64| {
        let told = Capture::default();
        for (_, f) in frames.iter().filter(|f| f64::from(f.0) <= ms) {
            told.0.lock().unwrap().push(f.clone());
        }
        fold(&told).0
    };
    assert_eq!(at(end), fold(&live).0);

    let page = Capture::default();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let out = Box::new(page.clone());
    let replay = ReplayStream::new(out, meta, file, "fp", end, 0.0);
    let run = tokio::spawn(replay.run(rx));
    // (paused, so that each point stays where it is)
    for to in [end, end / 2.0, 0.0, end / 4.0, end] {
        tx.send(ReplayCmd::Control {
            speed: 0.0,
            seek: to,
        })
        .unwrap();
        let mut tries = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let (held, want) = (fold(&page).0, at(to));
            if held == want {
                break;
            }
            tries += 1;
            assert!(tries < 60, "at {to} of {end}: {held:#?}\nlive {want:#?}");
        }
    }
    tx.send(ReplayCmd::Close).unwrap();
    run.await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without the options nothing is asked for and nothing is shown.
#[tokio::test]
async fn panels_that_are_off() {
    let cfg = ViewerConfig::new("Bot")
        .view_distance(2)
        .panels(PanelTracking::Off)
        .chat(ChatLog::Off);
    let [first, ..] = session(Viewer::new_inline(cfg), channel::ALL).await;
    let (page, count) = fold(&first);
    assert!(!count.contains_key(&s::CHAT));
    assert_eq!(page.patched[&s::TEAMS], json!({}));
    assert_eq!(page.patched[&s::SCORES], json!({}));
    assert_eq!(page.last[&s::TITLE], Value::Null);
    assert!(page.patched[&s::TABLIST].get("header").is_none());
    // the bot's own are always there
    assert_eq!(page.status.unwrap().health, 13.5);
    assert_eq!(page.patched[&s::WINDOW]["id"], 3);
}

/// A page that does not want the panels gets none of their messages.
#[tokio::test]
async fn a_page_without_panels() {
    let viewer = Viewer::new_inline(ViewerConfig::new("Bot").view_distance(2));
    let hub = viewer.hub();
    let page = Capture::default();
    let id = hub.add_revision(2, Box::new(page.clone()), "fp", 1 << 20, true);
    hub.want(id, 0);
    let mut bot = viewer.watch(Watched {
        viewer: viewer.clone(),
        first: page.clone(),
        late: Capture::default(),
        without: (u64::MAX, Capture::default()),
        tick: 10,
    });
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    let client = Client::new(addr, GameVersion::V1_8_9, Account::offline("Bot").unwrap());
    // (until the late page comes, which is told on its own)
    let run = async { tokio::join!(client.run(&mut bot), serve(l)).0 };
    tokio::time::timeout(Duration::from_secs(30), run)
        .await
        .expect("the session timed out")
        .unwrap();
    let (panels, count) = fold(&page);
    assert_eq!(panels, Panels::default());
    assert!(count.contains_key(&s::WORLD) && count.contains_key(&s::EQUIP2));
    let _ = EVE;
}
