//! An in-process 1.8 fake server for the plugin tests: offline login, a stone floor, an
//! inventory, and vanilla-like eating (a held right click on food finishes after 32 ticks with
//! entity status 9, the slot and the food level), hunger and death by chat command, and an
//! optional chest that opens an empty window (clicks in it are confirmed, not simulated).
//! Every serverbound play packet is logged.
//!
//! Chat commands: `/hunger N` (food level N), `/health H`, `/die`, `/creative`, `/survival`,
//! `/tp` (a teleport 3 blocks east). A respawn request answers with a respawn at full health.

#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{BufMut, BytesMut};
use ghast_client::connect::TargetAddr;
use ghast_client::{Account, BlockPos, Client, ClientError, GameVersion, SessionEnd};
use ghast_ext::Ext;
use ghast_protocol::types::ByteString;
use ghast_protocol::types::slot::legacy::{ItemStack, Slot};
use ghast_protocol::v1_8::play::clientbound as cb;
use ghast_protocol::v1_8::play::serverbound::ServerboundPlayPacket as Sb;
use ghast_protocol::{FrameDecoder, FrameEncoder, PacketSet, RawPacket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const STONE: u16 = 1 << 4;
pub const CHEST: u16 = 54 << 4 | 2;
pub const BREAD: i16 = 297;
pub const COOKED_BEEF: i16 = 364;
pub const ROTTEN_FLESH: i16 = 367;
pub const GOLDEN_APPLE: i16 = 322;
pub const STONE_SWORD: i16 = 272;

/// Hunger points of the foods the server knows.
fn points(id: i16) -> Option<i32> {
    match id {
        BREAD => Some(5),
        COOKED_BEEF => Some(8),
        ROTTEN_FLESH | GOLDEN_APPLE => Some(4),
        _ => None,
    }
}

/// The test world and the player's start.
#[derive(Clone)]
pub struct Setup {
    /// Raw 1.8 states (`id << 4 | meta`) in chunks -1..=1 (x, z in -16..=31), y 48..=79.
    pub blocks: HashMap<[i32; 3], u16>,
    /// Window-0 slot -> (item id, count): 9..=35 main, 36..=44 hotbar.
    pub inventory: Vec<(i16, i16, i8)>,
    /// Feet position after the join.
    pub spawn: [f64; 3],
    /// Health and food after the join.
    pub health: f32,
    pub food: i32,
    /// The server never finishes an eating (it ignores the use).
    pub cancel_eating: bool,
    /// A right click on this block opens an empty 27-slot chest window (id 1).
    pub chest: Option<[i32; 3]>,
}

impl Setup {
    /// A stone floor at y = 63 over all three chunks, the player at (8.5, 64, 8.5) with full
    /// health and food and an empty inventory.
    pub fn flat() -> Setup {
        let mut blocks = HashMap::new();
        for x in -16..32 {
            for z in -16..32 {
                blocks.insert([x, 63, z], STONE);
            }
        }
        Setup {
            blocks,
            inventory: Vec::new(),
            spawn: [8.5, 64.0, 8.5],
            health: 20.0,
            food: 20,
            cancel_eating: false,
            chest: None,
        }
    }

    pub fn block(mut self, p: [i32; 3], raw: u16) -> Setup {
        self.blocks.insert(p, raw);
        self
    }

    pub fn item(mut self, slot: i16, id: i16, count: i8) -> Setup {
        self.inventory.push((slot, id, count));
        self
    }
}

/// What the server saw (shared: readable while the session runs).
#[derive(Debug, Default, Clone)]
pub struct Log {
    /// Every serverbound play packet name, in order.
    pub packets: Vec<&'static str>,
    /// Selected hotbar slots.
    pub held: Vec<i16>,
    /// Uses of the held item (block_place with direction -1): the held item id.
    pub uses: Vec<i16>,
    /// Finished eatings: the item id.
    pub eaten: Vec<i16>,
    /// window_click (window, slot, button, mode).
    pub clicks: Vec<(u8, i16, i8, i8)>,
    /// Movement packets (one per client tick).
    pub ticks: u64,
    /// The last movement packet's position and look.
    pub pos: [f64; 3],
    pub look: (f32, f32),
    /// Sessions served.
    pub sessions: u32,
}

/// The log of a running server.
#[derive(Clone, Default)]
pub struct Shared(Arc<Mutex<Log>>);

impl Shared {
    pub fn get(&self) -> Log {
        self.0.lock().unwrap().clone()
    }
    fn with<R>(&self, f: impl FnOnce(&mut Log) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }
}

fn raw<P: ghast_protocol::Packet>(p: &P) -> RawPacket {
    RawPacket::from_packet(p).unwrap()
}

fn slot(id: i16, count: i8) -> Slot {
    if count <= 0 {
        return Slot::default();
    }
    Slot(Some(ItemStack {
        id,
        count,
        damage: 0,
        nbt: None,
    }))
}

/// A ground-up 1.8 chunk with sections 3 and 4 (y 48..=79).
fn chunk(cx: i32, cz: i32, blocks: &HashMap<[i32; 3], u16>) -> RawPacket {
    let mut d = BytesMut::with_capacity(2 * 12_288 + 256);
    for sy in 3..5 {
        for i in 0..4096 {
            let (x, z, y) = (i & 15, (i >> 4) & 15, i >> 8);
            let p = [cx * 16 + x, sy * 16 + y, cz * 16 + z];
            d.put_u16_le(blocks.get(&p).copied().unwrap_or(0));
        }
    }
    d.put_bytes(0, 2 * 2048);
    d.put_bytes(0xff, 2 * 2048);
    d.put_bytes(1, 256);
    raw(&cb::MapChunk {
        x: cx,
        z: cz,
        ground_up: true,
        bit_map: 0b11000,
        chunk_data: d.freeze(),
    })
}

struct Conn {
    stream: TcpStream,
    dec: FrameDecoder,
    enc: FrameEncoder,
}

impl Conn {
    async fn recv(&mut self) -> Option<RawPacket> {
        loop {
            if let Some(p) = self.dec.next_packet().ok()? {
                return Some(p);
            }
            let mut buf = [0u8; 8192];
            let n = self.stream.read(&mut buf).await.ok()?;
            if n == 0 {
                return None;
            }
            self.dec.push(&buf[..n]);
        }
    }

    async fn send(&mut self, p: &RawPacket) {
        self.enc.write_raw(p).unwrap();
        let out = self.enc.take();
        let _ = self.stream.write_all(&out).await;
    }
}

/// The player's state on the server.
struct Player {
    health: f32,
    food: i32,
    inv: Vec<(i16, i8)>,
    held: i16,
    /// The client tick an eating started (and the slot it eats from).
    eating: Option<(u64, usize)>,
}

impl Player {
    fn health(&self) -> RawPacket {
        raw(&cb::UpdateHealth {
            health: self.health,
            food: self.food,
            food_saturation: 0.0,
        })
    }
}

async fn serve(stream: TcpStream, setup: Setup, log: Shared) {
    let mut c = Conn {
        stream,
        dec: FrameDecoder::new(),
        enc: FrameEncoder::new(),
    };
    log.with(|l| l.sessions += 1);
    // Handshake, login start; offline success without compression.
    c.recv().await.unwrap();
    let ls = c.recv().await.unwrap();
    let name = ls
        .decode_as::<ghast_protocol::v1_8::login::serverbound::LoginStart>()
        .unwrap()
        .username
        .to_string();
    c.send(&raw(&ghast_protocol::v1_8::login::clientbound::Success {
        uuid: ByteString::from(ghast_auth::offline::offline_uuid(&name).to_string()),
        username: ByteString::from(name.as_str()),
    }))
    .await;
    c.send(&raw(&cb::Login {
        entity_id: 42,
        game_mode: 0,
        dimension: 0,
        difficulty: 1,
        max_players: 20,
        level_type: ByteString::from("flat"),
        reduced_debug_info: false,
    }))
    .await;
    for cx in -1..=1 {
        for cz in -1..=1 {
            c.send(&chunk(cx, cz, &setup.blocks)).await;
        }
    }
    let mut p = Player {
        health: setup.health,
        food: setup.food,
        inv: vec![(0, 0); 45],
        held: 0,
        eating: None,
    };
    for &(s, id, n) in &setup.inventory {
        p.inv[s as usize] = (id, n);
    }
    let items = |p: &Player| {
        raw(&cb::WindowItems {
            window_id: 0,
            items: p.inv.iter().map(|&(id, n)| slot(id, n)).collect(),
        })
    };
    c.send(&items(&p)).await;
    c.send(&p.health()).await;
    let [sx, sy, sz] = setup.spawn;
    let spawn = cb::Position {
        x: sx,
        y: sy,
        z: sz,
        yaw: 0.0,
        pitch: 0.0,
        flags: 0,
    };
    c.send(&raw(&spawn)).await;
    let mut keep_alive = 0i32;
    let mut beat = tokio::time::interval(Duration::from_millis(250));
    loop {
        let pkt = tokio::select! {
            pkt = c.recv() => pkt,
            _ = beat.tick() => {
                keep_alive += 1;
                c.send(&raw(&cb::KeepAlive { keep_alive_id: keep_alive })).await;
                continue;
            }
        };
        let Some(pkt) = pkt else { break };
        let Ok(pkt) = Sb::decode_raw(&pkt) else {
            continue;
        };
        log.with(|l| l.packets.push(pkt.name()));
        let moved = matches!(
            pkt,
            Sb::Flying(_) | Sb::Position(_) | Sb::Look(_) | Sb::PositionLook(_)
        );
        match pkt {
            Sb::Chat(m) => {
                let text = m.message.to_string();
                let arg = |prefix: &str| {
                    text.strip_prefix(prefix)
                        .and_then(|n| n.trim().parse::<f32>().ok())
                };
                if let Some(n) = arg("/hunger") {
                    p.food = n as i32;
                    c.send(&p.health()).await;
                } else if let Some(h) = arg("/health") {
                    p.health = h;
                    c.send(&p.health()).await;
                } else if text == "/uneffect" {
                    c.send(&raw(&cb::RemoveEntityEffect {
                        entity_id: 42,
                        effect_id: 10,
                    }))
                    .await;
                } else if text == "/die" {
                    p.health = 0.0;
                    p.eating = None;
                    c.send(&p.health()).await;
                } else if text == "/creative" || text == "/survival" {
                    c.send(&raw(&cb::GameStateChange {
                        reason: ghast_protocol::defs::p47::play::clientbound::GameStateChangeReason::CHANGE_GAME_MODE,
                        game_mode: if text == "/creative" { 1.0 } else { 0.0 },
                    }))
                    .await;
                } else if text == "/tp" {
                    c.send(&raw(&cb::Position {
                        x: sx + 3.0,
                        ..spawn.clone()
                    }))
                    .await;
                }
            }
            Sb::ClientCommand(_) if p.health <= 0.0 => {
                p.health = 20.0;
                p.food = 20;
                c.send(&raw(&cb::Respawn {
                    dimension: 0,
                    difficulty: 1,
                    gamemode: 0,
                    level_type: ByteString::from("flat"),
                }))
                .await;
                c.send(&p.health()).await;
                c.send(&items(&p)).await;
                c.send(&raw(&spawn)).await;
            }
            Sb::BlockPlace(b) if b.direction == -1 => {
                let k = 36 + p.held as usize;
                let id = p.inv[k].0;
                log.with(|l| l.uses.push(id));
                if !setup.cancel_eating
                    && let Some(n) = points(id)
                    && p.inv[k].1 > 0
                    && (p.food < 20 || id == GOLDEN_APPLE)
                {
                    let now = log.with(|l| l.ticks);
                    p.eating = Some((now, k));
                    let _ = n;
                }
            }
            Sb::BlockPlace(b)
                if setup
                    .chest
                    .is_some_and(|c| c == [b.location.x, b.location.y, b.location.z]) =>
            {
                c.send(&raw(&cb::OpenWindow {
                    window_id: 1,
                    inventory_type: ByteString::from("minecraft:chest"),
                    window_title: ByteString::from("{\"text\":\"Chest\"}"),
                    slot_count: 27,
                    entity_id: None,
                }))
                .await;
                let mut items = vec![Slot::default(); 27];
                items.extend(p.inv[9..45].iter().map(|&(id, n)| slot(id, n)));
                c.send(&raw(&cb::WindowItems {
                    window_id: 1,
                    items,
                }))
                .await;
            }
            // release use item: the eating stops
            Sb::BlockDig(d) if d.status == 5 => p.eating = None,
            Sb::HeldItemSlot(h) => {
                p.held = h.slot_id;
                p.eating = None;
                log.with(|l| l.held.push(h.slot_id));
            }
            Sb::WindowClick(w) => {
                log.with(|l| l.clicks.push((w.window_id, w.slot, w.mouse_button, w.mode)));
                if w.window_id == 0 && w.mode == 2 && (0..9).contains(&w.mouse_button) {
                    let a = w.slot as usize;
                    let b = 36 + w.mouse_button as usize;
                    p.inv.swap(a, b);
                }
                c.send(&raw(&cb::Transaction {
                    window_id: w.window_id as i8,
                    action: w.action,
                    accepted: true,
                }))
                .await;
            }
            Sb::Position(m) => log.with(|l| l.pos = [m.x, m.y, m.z]),
            Sb::PositionLook(m) => log.with(|l| {
                l.pos = [m.x, m.y, m.z];
                l.look = (m.yaw, m.pitch);
            }),
            Sb::Look(m) => log.with(|l| l.look = (m.yaw, m.pitch)),
            _ => {}
        }
        if moved {
            let now = log.with(|l| {
                l.ticks += 1;
                l.ticks
            });
            if let Some((start, k)) = p.eating
                && now >= start + 32
            {
                p.eating = None;
                let (id, n) = p.inv[k];
                p.inv[k] = (id, n - 1);
                p.food = (p.food + points(id).unwrap_or(0)).min(20);
                log.with(|l| l.eaten.push(id));
                c.send(&raw(&cb::EntityStatus {
                    entity_id: 42,
                    entity_status: 9,
                }))
                .await;
                c.send(&raw(&cb::SetSlot {
                    window_id: 0,
                    slot: k as i16,
                    item: slot(id, n - 1),
                }))
                .await;
                c.send(&p.health()).await;
                if id == GOLDEN_APPLE {
                    c.send(&raw(&cb::EntityEffect {
                        entity_id: 42,
                        effect_id: 10,
                        amplifier: 1,
                        duration: 100,
                        hide_particles: false,
                    }))
                    .await;
                }
            }
        }
    }
}

/// A fake server: serves one session per connection (a reconnect gets a fresh world from
/// `setup`), all logged into the same [`Shared`] log.
pub struct Server {
    pub addr: TargetAddr,
    pub log: Shared,
}

impl Server {
    pub async fn start(setup: Setup) -> Server {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = TargetAddr::from(l.local_addr().unwrap());
        let log = Shared::default();
        let shared = log.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = l.accept().await {
                tokio::spawn(serve(stream, setup.clone(), shared.clone()));
            }
        });
        Server { addr, log }
    }

    /// Runs `ext` for one session until it ends (the main task returns, by default). Panics
    /// after `secs` seconds.
    pub async fn run(&self, ext: &mut Ext, secs: u64) -> SessionEnd {
        let client = Client::new(
            self.addr.clone(),
            GameVersion::V1_8_9,
            Account::offline("Eater").unwrap(),
        )
        .read_timeout(Duration::from_secs(5))
        .login_timeout(Duration::from_secs(5));
        let end: Result<SessionEnd, ClientError> =
            tokio::time::timeout(Duration::from_secs(secs), client.run(ext))
                .await
                .expect("test session timed out");
        end.expect("session failed")
    }
}

/// Runs `ext` once against a fresh server; returns the end and the server's log.
pub async fn run(setup: Setup, ext: &mut Ext, secs: u64) -> (SessionEnd, Log) {
    let server = Server::start(setup).await;
    let end = server.run(ext, secs).await;
    // let the server read the last packets
    tokio::time::sleep(Duration::from_millis(100)).await;
    (end, server.log.get())
}

/// A block position (unused helper kept for symmetry with the ext tests).
pub fn pos(x: i32, y: i32, z: i32) -> BlockPos {
    BlockPos::new(x, y, z)
}
