//! An in-process 1.8 fake server for the helper tests: offline login, a small world, and
//! vanilla-like answers to digs, places, window clicks and chat. Every serverbound packet is
//! logged so the tests can check what reached the wire, and in which order.

#![allow(dead_code)]

use std::collections::HashMap;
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
pub const DIRT: u16 = 3 << 4;
pub const CHEST: u16 = 54 << 4 | 2;
pub const COBBLESTONE: i16 = 4;
pub const DIAMOND_PICKAXE: i16 = 278;
pub const BREAD: i16 = 297;
pub const CARROT_ON_A_STICK: i16 = 398;
pub const WRITABLE_BOOK: i16 = 386;

/// A chest's position and its items (slot, id, count).
pub type Chest = ([i32; 3], Vec<(i16, i16, i8)>);

/// The test world and the player's start.
pub struct Setup {
    /// Raw 1.8 states (`id << 4 | meta`) in chunks -1..=1 (x, z in -16..=31).
    pub blocks: HashMap<[i32; 3], u16>,
    /// Window-0 slot -> (item id, count): 9..=35 main, 36..=44 hotbar.
    pub inventory: Vec<(i16, i16, i8)>,
    /// A chest at this position opens a 27-slot window with these items (slot, id, count).
    pub chest: Option<Chest>,
    /// Feet position after the join.
    pub spawn: [f64; 3],
    /// Experience orbs (entity id, position) spawned after the join.
    pub orbs: Vec<(i32, [f64; 3])>,
    /// A zombie (entity id, position, hits that kill it) spawned after the join: the killing
    /// hit sends its death event, and the body goes one second later (the death animation).
    pub zombie: Option<(i32, [f64; 3], u32)>,
    /// A pig (entity id, position) spawned after the join: an interact seats the player
    /// (`attach_entity`), a sneaking `steer_vehicle` takes them off again.
    pub pig: Option<(i32, [f64; 3])>,
    /// The server takes the drop key's clicks and gives the stack back at once (a protection
    /// plugin that cancels the drop).
    pub keeps_drops: bool,
    /// The pig lets the player off only 2.5 s after the first sneak, and the server says
    /// nothing for the first 2 s of that (a lag spike).
    pub slow_dismount: bool,
    /// The player inventory's n-th click (from 1) is refused: nothing moved, the stack the
    /// click before picked up stays on the cursor.
    pub refused_click: Option<usize>,
}

impl Setup {
    /// A stone floor at y = 63 over all three chunks, the player at (8.5, 64, 8.5).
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
            chest: None,
            spawn: [8.5, 64.0, 8.5],
            orbs: Vec::new(),
            zombie: None,
            pig: None,
            keeps_drops: false,
            slow_dismount: false,
            refused_click: None,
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

/// What the server saw.
#[derive(Debug, Default, Clone)]
pub struct Log {
    /// Every serverbound play packet name, in order.
    pub packets: Vec<&'static str>,
    /// block_dig (status, position).
    pub digs: Vec<(i32, BlockPos)>,
    /// block_place (clicked block, face).
    pub places: Vec<(BlockPos, i8)>,
    /// window_click (window, slot, button, mode).
    pub clicks: Vec<(u8, i16, i8, i8)>,
    /// Chat lines.
    pub chats: Vec<String>,
    /// Selected hotbar slots.
    pub held: Vec<i16>,
    /// The last movement packet's position and look.
    pub pos: [f64; 3],
    pub look: (f32, f32),
    /// The final world.
    pub blocks: HashMap<[i32; 3], u16>,
    /// use_entity attacks: (target, whether the target was already dead).
    pub attacks: Vec<(i32, bool)>,
    /// Every attach_entity the server sent for the player (vehicle id, -1 = off).
    pub rides: Vec<i32>,
}

fn raw<P: ghast_protocol::Packet>(p: &P) -> RawPacket {
    RawPacket::from_packet(p).unwrap()
}

fn slot(id: i16, count: i8) -> Slot {
    Slot(Some(ItemStack {
        id,
        count,
        damage: 0,
        nbt: None,
    }))
}

fn chat(text: &str) -> RawPacket {
    raw(&cb::Chat {
        message: ByteString::from(format!(r#"{{"text":"{text}"}}"#)),
        position: 0,
    })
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

fn offset(p: BlockPos, face: i8) -> BlockPos {
    match face {
        0 => BlockPos::new(p.x, p.y - 1, p.z),
        1 => BlockPos::new(p.x, p.y + 1, p.z),
        2 => BlockPos::new(p.x, p.y, p.z - 1),
        3 => BlockPos::new(p.x, p.y, p.z + 1),
        4 => BlockPos::new(p.x - 1, p.y, p.z),
        _ => BlockPos::new(p.x + 1, p.y, p.z),
    }
}

async fn serve(l: TcpListener, setup: Setup) -> Log {
    let (stream, _) = l.accept().await.unwrap();
    let mut c = Conn {
        stream,
        dec: FrameDecoder::new(),
        enc: FrameEncoder::new(),
    };
    let mut log = Log::default();
    let mut blocks = setup.blocks;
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
            c.send(&chunk(cx, cz, &blocks)).await;
        }
    }
    let mut inv: Vec<Slot> = vec![Slot::default(); 45];
    for &(s, id, n) in &setup.inventory {
        inv[s as usize] = slot(id, n);
    }
    c.send(&raw(&cb::WindowItems {
        window_id: 0,
        items: inv.clone(),
    }))
    .await;
    let [sx, sy, sz] = setup.spawn;
    c.send(&raw(&cb::Position {
        x: sx,
        y: sy,
        z: sz,
        yaw: 0.0,
        pitch: 0.0,
        flags: 0,
    }))
    .await;
    for &(id, [x, y, z]) in &setup.orbs {
        c.send(&raw(&cb::SpawnEntityExperienceOrb {
            entity_id: id,
            x: (x * 32.0) as i32,
            y: (y * 32.0) as i32,
            z: (z * 32.0) as i32,
            count: 1,
        }))
        .await;
    }
    if let Some((id, [x, y, z], _)) = setup.zombie {
        c.send(&raw(&cb::SpawnEntityLiving {
            entity_id: id,
            r#type: 54,
            x: (x * 32.0) as i32,
            y: (y * 32.0) as i32,
            z: (z * 32.0) as i32,
            yaw: 0,
            pitch: 0,
            head_pitch: 0,
            velocity: ghast_protocol::v1_8::types::Vec3i16 { x: 0, y: 0, z: 0 },
            metadata: Vec::new(),
        }))
        .await;
    }
    if let Some((id, [x, y, z])) = setup.pig {
        c.send(&raw(&cb::SpawnEntityLiving {
            entity_id: id,
            r#type: 90,
            x: (x * 32.0) as i32,
            y: (y * 32.0) as i32,
            z: (z * 32.0) as i32,
            yaw: 0,
            pitch: 0,
            head_pitch: 0,
            velocity: ghast_protocol::v1_8::types::Vec3i16 { x: 0, y: 0, z: 0 },
            metadata: Vec::new(),
        }))
        .await;
    }
    let mut riding = false;
    let mut first_sneak: Option<std::time::Instant> = None;
    let mut zombie_hits = 0u32;
    let mut zombie_died: Option<std::time::Instant> = None;
    let mut held = 0i16;
    let mut keep_alive = 0i32;
    let mut beat = tokio::time::interval(Duration::from_millis(250));
    loop {
        let p = tokio::select! {
            p = c.recv() => p,
            _ = beat.tick() => {
                keep_alive += 1;
                c.send(&raw(&cb::KeepAlive { keep_alive_id: keep_alive })).await;
                if let (Some((id, ..)), Some(t)) = (setup.zombie, zombie_died)
                    && t.elapsed() >= Duration::from_secs(1)
                {
                    zombie_died = None;
                    c.send(&raw(&cb::EntityDestroy { entity_ids: vec![id] })).await;
                }
                continue;
            }
        };
        let Some(p) = p else { break };
        let Ok(pkt) = Sb::decode_raw(&p) else {
            continue;
        };
        log.packets.push(pkt.name());
        match pkt {
            Sb::Chat(m) => {
                let text = m.message.to_string();
                log.chats.push(text.clone());
                if text == "/tp" {
                    c.send(&raw(&cb::Position {
                        x: sx + 3.0,
                        y: sy,
                        z: sz,
                        yaw: 90.0,
                        pitch: 0.0,
                        flags: 0,
                    }))
                    .await;
                } else if text == "/die" {
                    c.send(&raw(&cb::UpdateHealth {
                        health: 0.0,
                        food: 20,
                        food_saturation: 5.0,
                    }))
                    .await;
                } else if text == "/pickup" {
                    // the player picks up every orb (the server's collect, then its removal)
                    for &(id, _) in &setup.orbs {
                        c.send(&raw(&cb::Collect {
                            collected_entity_id: id,
                            collector_entity_id: 42,
                        }))
                        .await;
                        c.send(&raw(&cb::EntityDestroy {
                            entity_ids: vec![id],
                        }))
                        .await;
                    }
                } else if text == "/title" {
                    // the vanilla order of `/title @s times`, `subtitle`, `title`
                    for (action, t, times) in [
                        (2, None, Some((5, 20, 5))),
                        (1, Some("sub"), None),
                        (0, Some("Hello"), None),
                    ] {
                        c.send(&raw(&cb::Title {
                            action,
                            text: t.map(|t| ByteString::from(format!("{{\"text\":\"{t}\"}}"))),
                            fade_in: times.map(|t: (i32, i32, i32)| t.0),
                            stay: times.map(|t| t.1),
                            fade_out: times.map(|t| t.2),
                        }))
                        .await;
                    }
                } else if text == "/map" {
                    // map 0's data: a 2 x 1 patch at (3, 4) and one icon
                    c.send(&raw(&cb::Map {
                        item_damage: 0,
                        scale: 1,
                        icons: vec![cb::MapIcons {
                            direction_and_type: 0x12,
                            x: -4,
                            z: 6,
                        }],
                        columns: 2,
                        rows: Some(1),
                        x: Some(3),
                        y: Some(4),
                        data: Some(bytes::Bytes::from_static(&[0x1a, 0x1b])),
                    }))
                    .await;
                } else if text == "/frame" {
                    // An item frame (object 71, entity 950) in block (1, 65, 2) on the wall
                    // block (1, 65, 1), facing south (data 0), showing map 5 turned by 6
                    // eighths; map 5's data half a second later.
                    let mut s = BytesMut::new();
                    s.put_slice(&[0xB6, 0x07, 71]); // VarInt 950, type
                    for v in [32 + 16, 65 * 32 + 16, 2 * 32 + 1] {
                        s.put_i32(v);
                    }
                    s.put_slice(&[0, 0]);
                    s.put_i32(0);
                    c.send(&RawPacket::new(cb::id::SPAWN_ENTITY, s.freeze()))
                        .await;
                    let mut m = BytesMut::new();
                    m.put_slice(&[0xB6, 0x07, (5 << 5) | 8]); // the framed item
                    m.put_i16(358); // filled_map, damage = map id 5
                    m.put_i8(1);
                    m.put_i16(5);
                    m.put_u8(0);
                    m.put_slice(&[9, 6, 0x7F]); // rotation byte 6
                    c.send(&RawPacket::new(cb::id::ENTITY_METADATA, m.freeze()))
                        .await;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    c.send(&raw(&cb::Map {
                        item_damage: 5,
                        scale: 0,
                        icons: vec![],
                        columns: 1,
                        rows: Some(1),
                        x: Some(0),
                        y: Some(0),
                        data: Some(bytes::Bytes::from_static(&[0x22])),
                    }))
                    .await;
                } else if let Some(cmd) = text.strip_prefix('/') {
                    c.send(&chat(&format!("pong {cmd}"))).await;
                } else {
                    c.send(&chat(&format!("<{name}> {text}"))).await;
                }
            }
            Sb::BlockDig(d) => {
                log.digs.push((d.status, d.location));
                let l = d.location;
                if d.status == 2 {
                    blocks.insert([l.x, l.y, l.z], 0);
                    c.send(&raw(&cb::BlockChange {
                        location: l,
                        r#type: 0,
                    }))
                    .await;
                }
            }
            Sb::BlockPlace(b) => {
                let l = b.location;
                log.places.push((l, b.direction));
                if b.direction < 0 {
                    continue;
                }
                if let Some((cp, items)) = &setup.chest
                    && *cp == [l.x, l.y, l.z]
                {
                    c.send(&raw(&cb::OpenWindow {
                        window_id: 1,
                        inventory_type: ByteString::from("minecraft:chest"),
                        window_title: ByteString::from(r#"{"text":"Chest"}"#),
                        slot_count: 27,
                        entity_id: None,
                    }))
                    .await;
                    let mut w: Vec<Slot> = vec![Slot::default(); 63];
                    for &(s, id, n) in items {
                        w[s as usize] = slot(id, n);
                    }
                    // Player main (window 0 slots 9..=35) and hotbar (36..=44) follow.
                    for k in 9..45 {
                        w[27 + k - 9] = inv[k].clone();
                    }
                    c.send(&raw(&cb::WindowItems {
                        window_id: 1,
                        items: w,
                    }))
                    .await;
                    continue;
                }
                let stack = inv[36 + held as usize].0.clone();
                if let Some(s) = stack
                    && (1..256).contains(&s.id)
                {
                    let t = offset(l, b.direction);
                    let r = (s.id as u16) << 4;
                    blocks.insert([t.x, t.y, t.z], r);
                    c.send(&raw(&cb::BlockChange {
                        location: t,
                        r#type: i32::from(r),
                    }))
                    .await;
                }
            }
            Sb::UseEntity(u) if u.mouse == 1 => {
                let dead = zombie_hits > 0
                    && setup
                        .zombie
                        .is_some_and(|(id, _, n)| id == u.target && zombie_hits >= n);
                log.attacks.push((u.target, dead));
                if let Some((id, _, n)) = setup.zombie
                    && id == u.target
                    && !dead
                {
                    zombie_hits += 1;
                    if zombie_hits >= n {
                        c.send(&raw(&cb::EntityStatus {
                            entity_id: id,
                            entity_status: 3,
                        }))
                        .await;
                        zombie_died = Some(std::time::Instant::now());
                    }
                }
            }
            Sb::UseEntity(u) if u.mouse == 0 => {
                if let Some((id, _)) = setup.pig
                    && id == u.target
                    && !riding
                {
                    riding = true;
                    log.rides.push(id);
                    c.send(&raw(&cb::AttachEntity {
                        entity_id: 42,
                        vehicle_id: id,
                        leash: false,
                    }))
                    .await;
                }
            }
            Sb::SteerVehicle(v) if riding && v.jump & 2 != 0 => {
                if setup.slow_dismount {
                    let first = first_sneak.is_none();
                    let since = *first_sneak.get_or_insert_with(std::time::Instant::now);
                    if first {
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                    if since.elapsed() < Duration::from_millis(2500) {
                        continue;
                    }
                }
                riding = false;
                log.rides.push(-1);
                c.send(&raw(&cb::AttachEntity {
                    entity_id: 42,
                    vehicle_id: -1,
                    leash: false,
                }))
                .await;
            }
            Sb::HeldItemSlot(h) => {
                held = h.slot_id;
                log.held.push(h.slot_id);
            }
            Sb::WindowClick(w) => {
                log.clicks
                    .push((w.window_id, w.slot, w.mouse_button, w.mode));
                let refused = setup.refused_click == Some(log.clicks.len());
                c.send(&raw(&cb::Transaction {
                    window_id: w.window_id as i8,
                    action: w.action,
                    accepted: !refused,
                }))
                .await;
                if refused {
                    let from = log.clicks[log.clicks.len() - 2].1 as usize;
                    let mut items = inv.clone();
                    let cursor = std::mem::take(&mut items[from]);
                    c.send(&raw(&cb::WindowItems {
                        window_id: 0,
                        items,
                    }))
                    .await;
                    c.send(&raw(&cb::SetSlot {
                        window_id: -1,
                        slot: -1,
                        item: cursor,
                    }))
                    .await;
                }
                if setup.keeps_drops && w.mode == 4 && w.window_id == 0 {
                    c.send(&raw(&cb::SetSlot {
                        window_id: 0,
                        slot: w.slot,
                        item: inv[w.slot as usize].clone(),
                    }))
                    .await;
                }
            }
            Sb::Position(m) => log.pos = [m.x, m.y, m.z],
            Sb::PositionLook(m) => {
                log.pos = [m.x, m.y, m.z];
                log.look = (m.yaw, m.pitch);
            }
            Sb::Look(m) => log.look = (m.yaw, m.pitch),
            Sb::TabComplete(t) => {
                log.chats.push(format!("tab {}", t.text));
                let matches = if &*t.text == "/ti" {
                    vec!["/time", "/title"]
                } else {
                    Vec::new()
                };
                c.send(&raw(&cb::TabComplete {
                    matches: matches.into_iter().map(ByteString::from).collect(),
                }))
                .await;
            }
            _ => {}
        }
    }
    log.blocks = blocks;
    log
}

/// Runs `ext` against a fake server built from `setup` until the session ends (the main
/// task returns, by default). Panics after `secs` seconds.
pub async fn run(setup: Setup, ext: &mut Ext, secs: u64) -> (SessionEnd, Log) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    let server = tokio::spawn(serve(l, setup));
    let client = Client::new(
        addr,
        GameVersion::V1_8_9,
        Account::offline("Helper").unwrap(),
    )
    .read_timeout(Duration::from_secs(5))
    .login_timeout(Duration::from_secs(5));
    let end: Result<SessionEnd, ClientError> =
        tokio::time::timeout(Duration::from_secs(secs), client.run(ext))
            .await
            .expect("test session timed out");
    let log = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("server did not end")
        .unwrap();
    (end.expect("session failed"), log)
}
