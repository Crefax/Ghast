//! An in-process fake server for every game version (`versions.rs`): offline login (26.x: the
//! login and configuration of a captured vanilla session), a small world, and vanilla-like
//! answers to digs, places, window clicks, entity actions and chat. The version-specific
//! packets live behind [`Proto`] (`legacy.rs`: 1.8.9, 1.12.2, 1.16.5; `modern.rs`: 26.x);
//! the world, the inventory and the scripted answers are shared.

#![allow(dead_code)]

use std::collections::HashMap;
use std::time::Duration;

use ghast_client::connect::TargetAddr;
use ghast_client::{Account, BlockPos, Client, ClientError, GameVersion, SessionEnd};
use ghast_ext::Ext;
use ghast_protocol::{FrameDecoder, FrameEncoder, RawPacket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
pub mod legacy;
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
pub mod modern;

/// The player's entity id.
pub const PLAYER: i32 = 42;
/// The entity id of the player's fishing bobber.
pub const BOBBER: i32 = 500;

/// A chest's position and its items (slot, item, count).
pub type Chest = ([i32; 3], Vec<(usize, &'static str, i8)>);

/// The window the chest opens ([`Setup::menu`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    /// 27 slots.
    Chest,
    /// Input, fuel and output.
    Furnace,
    /// Mob 77's (a horse): saddle, armour and a chest of 15 slots.
    Mount,
    /// 27 slots that take no shulker box (1.11+).
    Shulker,
}

impl Menu {
    pub fn slots(self) -> usize {
        match self {
            Menu::Chest | Menu::Shulker => 27,
            Menu::Furnace => 3,
            Menu::Mount => 17,
        }
    }
}

/// A slot of the fake inventory: (item name, count).
pub type Item = Option<(&'static str, i8)>;

/// The test world and the player's start (version-free: blocks and items by registry name).
pub struct Setup {
    /// Blocks in y 48..=79 of chunks -1..=1 (x, z in -16..=31); everything else is air.
    pub blocks: HashMap<[i32; 3], &'static str>,
    /// Window-0 slot -> (item, count): 9..=35 main, 36..=44 hotbar. `name{stone}`: the item may
    /// break stone in adventure mode.
    pub inventory: Vec<(usize, &'static str, i8)>,
    /// A chest at this position opens a 27-slot window with these items (slot, item, count).
    pub chest: Option<Chest>,
    /// Another window than a chest's.
    pub menu: Menu,
    /// Feet position after the join.
    pub spawn: [f64; 3],
    /// Experience orbs (entity id, position) spawned after the join.
    pub orbs: Vec<(i32, [f64; 3])>,
    /// Mobs (entity id, type, position, hits that kill it) spawned after the join. A pig
    /// seats the player on an interact and lets them off on a sneak.
    pub mobs: Vec<(i32, &'static str, [f64; 3], u32)>,
    /// What happens to each cast's bobber in turn (none left: it just floats).
    pub catches: Vec<Catch>,
    /// A mob that walks on `/go`: (entity id, the positions it is teleported to, one every
    /// 50 ms of wall time).
    pub route: Option<(i32, Vec<[f64; 3]>)>,
    /// The player joins dead (health 0 right after the world).
    pub dead: bool,
    /// Game time of the `update_time` the server sends with every keep-alive beat (+5 per
    /// beat, as if the server ran 20 ticks a second); `None`: no time updates.
    pub time: Option<i64>,
    /// What a block turns into when a dig on it starts (redstone ore lights up).
    pub dig_starts: Vec<([i32; 3], &'static str)>,
    /// What a broken block leaves (air when not listed).
    pub dig_leaves: Vec<([i32; 3], &'static str)>,
    /// Adventure mode from right after the world on.
    pub adventure: bool,
    /// The start of a dig unloads its chunk.
    pub unload_on_dig: bool,
    /// Placements and bucket uses are refused like a protected region's: the server sends the
    /// blocks and the inventory as they were.
    pub refuse: bool,
    /// A boarding teleports the player first, as real servers do.
    pub seat_teleports: bool,
    /// Wall time before the server answers a placement or an item use.
    pub lag: Duration,
    /// Wall time between a chest's window and its contents.
    pub contents_late: Duration,
    /// The living flags that end a meal come after the finish: with the next item use, which
    /// they meet on the client. The player stays hungry.
    pub late_use_flags: bool,
}

/// The fate of a cast bobber, after the given milliseconds of wall time.
#[derive(Debug, Clone, Copy)]
pub enum Catch {
    /// A fish bites (the bobber stays until reeled in).
    Bite(u64),
    /// The server removes the bobber without a bite.
    Lost(u64),
}

/// Where the fake server throws the bobber.
pub const BOBBER_AT: [f64; 3] = [8.5, 63.0, 12.5];

impl Setup {
    /// A stone floor at y = 63 over all three chunks, the player at (8.5, 64, 8.5).
    pub fn flat() -> Setup {
        let mut blocks = HashMap::new();
        for x in -16..32 {
            for z in -16..32 {
                blocks.insert([x, 63, z], "stone");
            }
        }
        Setup {
            blocks,
            inventory: Vec::new(),
            chest: None,
            menu: Menu::Chest,
            spawn: [8.5, 64.0, 8.5],
            orbs: Vec::new(),
            mobs: Vec::new(),
            catches: Vec::new(),
            route: None,
            dead: false,
            time: None,
            dig_starts: Vec::new(),
            dig_leaves: Vec::new(),
            adventure: false,
            unload_on_dig: false,
            refuse: false,
            seat_teleports: false,
            lag: Duration::ZERO,
            contents_late: Duration::ZERO,
            late_use_flags: false,
        }
    }

    pub fn block(mut self, p: [i32; 3], name: &'static str) -> Setup {
        self.blocks.insert(p, name);
        self
    }

    pub fn item(mut self, slot: usize, name: &'static str, count: i8) -> Setup {
        self.inventory.push((slot, name, count));
        self
    }

    pub fn mob(mut self, id: i32, kind: &'static str, pos: [f64; 3], hits: u32) -> Setup {
        self.mobs.push((id, kind, pos, hits));
        self
    }
}

/// What the server saw.
#[derive(Debug, Default, Clone)]
pub struct Log {
    /// Every serverbound play packet name, in order.
    pub packets: Vec<&'static str>,
    /// Digs (status, position).
    pub digs: Vec<(i32, BlockPos)>,
    /// Block places (clicked block, face).
    pub places: Vec<(BlockPos, i32)>,
    /// Item uses (right clicks into the air).
    pub uses: u32,
    /// Window clicks (window, slot, button, mode).
    pub clicks: Vec<(i32, i16, i8, i32)>,
    /// Chat lines and commands (with their `/`).
    pub chats: Vec<String>,
    /// Selected hotbar slots.
    pub held: Vec<i16>,
    /// The last movement packet's position and look.
    pub pos: [f64; 3],
    pub look: (f32, f32),
    /// The final world.
    pub blocks: HashMap<[i32; 3], &'static str>,
    /// Sign texts the client sent (position, the four lines as the packet carries them).
    pub signs: Vec<(BlockPos, [String; 4])>,
    /// Book edits (signed, the packet's body: the pages are in there as plain bytes).
    pub books: Vec<(bool, Vec<u8>)>,
    /// Riding jumps (jump boost).
    pub jumps: Vec<i32>,
    /// Reel-ins: whether a fish was on the hook.
    pub reeled: Vec<bool>,
    /// What the server did with the player's bed: `Some(bed)` put in, `None` woken up.
    pub sleeps: Vec<Option<BlockPos>>,
    /// Attacks: (target, whether the target was already dead).
    pub attacks: Vec<(i32, bool)>,
    /// Interacts (target).
    pub interacts: Vec<i32>,
    /// Every seat change the server sent for the player (vehicle id, -1 = off).
    pub rides: Vec<i32>,
    /// Out-of-order `sequence`s of 26.x block actions (must stay empty).
    pub bad_sequences: Vec<i32>,
    /// Respawn requests (`client_command` perform respawn).
    pub respawns: u32,
}

/// A serverbound play packet, version-free.
#[derive(Debug)]
pub enum In {
    /// A chat line or a command (with its `/`).
    Chat(String),
    Dig {
        status: i32,
        pos: BlockPos,
        seq: Option<i32>,
    },
    Place {
        pos: BlockPos,
        face: i32,
        seq: Option<i32>,
    },
    UseItem {
        seq: Option<i32>,
    },
    Attack(i32),
    Interact(i32),
    /// A sneak start (an entity action or the 26.x input packet).
    Sneak,
    Held(i16),
    Click {
        window: i32,
        slot: i16,
        button: i8,
        mode: i32,
        action: i16,
    },
    Move {
        pos: Option<[f64; 3]>,
        look: Option<(f32, f32)>,
    },
    /// `client_command`: perform respawn.
    Respawn,
    /// `update_sign` (the lines as the packet carries them; 1.8: JSON).
    Sign {
        pos: BlockPos,
        lines: [String; 4],
    },
    /// A book edit (1.8 / 1.12: the `MC|BEdit` / `MC|BSign` payload; `edit_book` after).
    Book {
        sign: bool,
        body: Vec<u8>,
    },
    /// The entity action "stop sleeping" (Leave Bed).
    LeaveBed,
    /// The entity action "start riding jump" with its jump boost (the bar × 100).
    RideJump(i32),
    /// A tab-completion request (1.13+: with its transaction id).
    TabComplete {
        id: Option<i32>,
        text: String,
    },
    Other,
}

/// One version's packets.
pub trait Proto {
    const GAME: GameVersion;
    /// The network state of a block (by registry name; air is 0).
    fn state(name: &str) -> u32;
    /// Handshake and login (26.x: also the configuration) up to the play state; the
    /// player's name.
    #[allow(async_fn_in_trait)]
    async fn login(c: &mut Conn) -> String;
    /// The join game (and what a version needs before its chunks).
    fn join() -> Vec<RawPacket>;
    /// A chunk column with sections for y 48..=79 (`state` of every block there).
    fn chunk(cx: i32, cz: i32, state: &dyn Fn([i32; 3]) -> u32) -> RawPacket;
    /// What follows the chunks (26.x: the level-load start event and the world's age).
    fn after_chunks(_age: i64) -> Vec<RawPacket> {
        Vec::new()
    }
    fn items(window: u8, items: &[Item]) -> RawPacket;
    fn position(p: [f64; 3], yaw: f32, teleport_id: i32) -> RawPacket;
    fn keep_alive(id: i32) -> RawPacket;
    fn chat(text: &str) -> RawPacket;
    fn block_change(pos: BlockPos, state: u32) -> RawPacket;
    /// A chunk column goes.
    fn unload(cx: i32, cz: i32) -> RawPacket;
    /// The 26.x answer to a block action's sequence.
    fn ack(_seq: i32) -> Option<RawPacket> {
        None
    }
    fn open_menu(window: u8, menu: Menu) -> RawPacket;
    /// The legacy click confirm.
    fn confirm(window: u8, action: i16) -> Option<RawPacket>;
    fn spawn_orb(id: i32, p: [f64; 3]) -> RawPacket;
    fn spawn_mob(id: i32, kind: &str, p: [f64; 3]) -> RawPacket;
    fn collect(collected: i32, collector: i32) -> RawPacket;
    fn destroy(id: i32) -> RawPacket;
    fn status(id: i32, status: i8) -> RawPacket;
    /// The player sits on `vehicle` (`None`: gets off `from`).
    fn seat(vehicle: Option<i32>, from: i32) -> RawPacket;
    /// An entity swings its main arm.
    fn swing(id: i32) -> RawPacket;
    /// A fishing bobber owned by `owner`.
    fn bobber(id: i32, owner: i32, p: [f64; 3]) -> RawPacket;
    /// An item cooldown (`None` on 1.8, which has none).
    fn cooldown(item: &str, ticks: i32) -> Option<RawPacket>;
    /// `update_health`.
    fn health(hp: f32, food: i32) -> RawPacket;
    /// The game mode turns to adventure.
    fn adventure() -> RawPacket;
    /// `update_time` with game time `age` (the day clock at noon, standing still).
    fn time(age: i64) -> RawPacket;
    /// The player's living flags, all off: no item in use (`None`: 1.8 has none).
    fn no_use_flags() -> Option<RawPacket>;
    /// A world border around (8, -8) that shrinks from 60 to 40 within 1000 s.
    fn border() -> RawPacket;
    /// A respawn into the same world (the client waits for chunks and a position again).
    fn respawn() -> RawPacket;
    /// The answer to a tab completion of `/ti`: `/time` and `/title` (1.13+: `time` and
    /// `title` replacing the 2 characters after the `/`).
    fn tab_answer(id: Option<i32>, matches: &[&str]) -> RawPacket;
    /// `/title @s times 5 20 5`, `subtitle "sub"` and `title "Hello"` in vanilla's order.
    fn titles() -> Vec<RawPacket>;
    /// The sign item and the block it places (1.8 / 1.12: `sign`, `standing_sign`).
    fn sign_names() -> (&'static str, &'static str);
    /// The bed block (1.8 / 1.12: `bed`; after: `red_bed`).
    fn bed_block() -> &'static str;
    /// `open_sign_entity` (26.x: the front side).
    fn open_sign(pos: BlockPos) -> RawPacket;
    /// The player goes to sleep in `bed` (1.8 / 1.12: `bed`; after: the player's sleeping
    /// position in its entity data) or wakes up (`None`; 1.8 / 1.12: animation 2).
    fn sleep(bed: Option<BlockPos>) -> RawPacket;
    /// A fish bites the bobber at `at` (1.8 / 1.12: the splash sound there; after: the
    /// bobber's biting flag).
    fn bite(at: [f64; 3]) -> RawPacket;
    /// Saddles mount `id` (1.8 – 1.16.5: the horse flags tame + saddled in its entity data;
    /// 26.x: a saddle in its saddle equipment slot).
    fn saddle(id: i32) -> RawPacket;
    /// Entity `id` moves to `p` (an absolute entity teleport, on the ground).
    fn move_entity(id: i32, p: [f64; 3]) -> RawPacket;
    fn decode(raw: &RawPacket) -> (&'static str, In);
}

pub struct Conn {
    pub stream: TcpStream,
    pub dec: FrameDecoder,
    pub enc: FrameEncoder,
}

impl Conn {
    pub async fn recv(&mut self) -> Option<RawPacket> {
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

    pub fn queue(&mut self, p: &RawPacket) {
        self.enc.write_raw(p).unwrap();
    }

    pub async fn flush(&mut self) {
        let out = self.enc.take();
        let _ = self.stream.write_all(&out).await;
    }

    pub async fn send(&mut self, p: &RawPacket) {
        self.queue(p);
        self.flush().await;
    }
}

fn offset(p: BlockPos, face: i32) -> BlockPos {
    match face {
        0 => BlockPos::new(p.x, p.y - 1, p.z),
        1 => BlockPos::new(p.x, p.y + 1, p.z),
        2 => BlockPos::new(p.x, p.y, p.z - 1),
        3 => BlockPos::new(p.x, p.y, p.z + 1),
        4 => BlockPos::new(p.x - 1, p.y, p.z),
        _ => BlockPos::new(p.x + 1, p.y, p.z),
    }
}

/// Items that place a block of the same name.
fn block_item(name: &str) -> bool {
    matches!(name, "cobblestone" | "dirt" | "stone")
}

async fn serve<P: Proto>(l: TcpListener, setup: Setup) -> Log {
    let (stream, _) = l.accept().await.unwrap();
    let mut c = Conn {
        stream,
        dec: FrameDecoder::new(),
        enc: FrameEncoder::new(),
    };
    let mut log = Log::default();
    let mut blocks = setup.blocks;
    let name = P::login(&mut c).await;
    for p in P::join() {
        c.queue(&p);
    }
    let mut inv: Vec<Item> = vec![None; 45];
    for &(s, n, k) in &setup.inventory {
        inv[s] = Some((n, k));
    }
    queue_world::<P>(&mut c, &blocks, &inv, setup.spawn, 1, setup.time);
    if setup.dead {
        c.queue(&P::health(0.0, 20));
    }
    if setup.adventure {
        c.queue(&P::adventure());
    }
    let mut game_time = setup.time;
    let [sx, sy, sz] = setup.spawn;
    for &(id, p) in &setup.orbs {
        c.queue(&P::spawn_orb(id, p));
    }
    for &(id, kind, p, _) in &setup.mobs {
        c.queue(&P::spawn_mob(id, kind, p));
        if matches!(kind, "horse" | "camel") {
            c.queue(&P::saddle(id));
        }
    }
    c.flush().await;
    let mut seat: Option<i32> = None;
    let mut bobber = false;
    let mut hits: HashMap<i32, u32> = HashMap::new();
    let mut died: Vec<(i32, std::time::Instant)> = Vec::new();
    let mut held = 0i16;
    let mut last_seq = -1;
    let mut keep_alive = 0i32;
    let mut teleport = 1;
    let mut food = 20;
    // the end of an eating player's use (vanilla: 32 ticks, ended by the server)
    let mut eaten: Option<tokio::time::Instant> = None;
    let mut flags_due = false;
    let mut beat = tokio::time::interval(Duration::from_millis(250));
    let mut catches = setup.catches.iter().copied();
    // the route mob's next step: when, and its index
    let mut walking: Option<(tokio::time::Instant, usize)> = None;
    // the fate of the bobber that is out, and when
    let mut fate: Option<(tokio::time::Instant, Catch)> = None;
    let mut bitten = false;
    // every position the client sent
    let mut sent: Vec<[f64; 3]> = vec![setup.spawn];
    loop {
        let eat_end = eaten.unwrap_or_else(tokio::time::Instant::now);
        let fate_at = fate.map_or_else(tokio::time::Instant::now, |f| f.0);
        let step_at = walking.map_or_else(tokio::time::Instant::now, |w| w.0);
        let p = tokio::select! {
            p = c.recv() => p,
            _ = tokio::time::sleep_until(step_at), if walking.is_some() => {
                let (at, k) = walking.take().unwrap();
                if let Some((id, route)) = &setup.route
                    && let Some(&p) = route.get(k)
                {
                    c.send(&P::move_entity(*id, p)).await;
                    walking = Some((at + Duration::from_millis(50), k + 1));
                }
                continue;
            }
            _ = tokio::time::sleep_until(fate_at), if fate.is_some() => {
                match fate.take().map(|f| f.1) {
                    Some(Catch::Bite(_)) => {
                        bitten = true;
                        c.queue(&P::bite(BOBBER_AT));
                    }
                    _ => {
                        bobber = false;
                        c.queue(&P::destroy(BOBBER));
                    }
                }
                c.flush().await;
                continue;
            }
            _ = tokio::time::sleep_until(eat_end), if eaten.is_some() => {
                eaten = None;
                flags_due = setup.late_use_flags;
                food = if flags_due { 10 } else { 20 };
                c.queue(&P::status(PLAYER, 9));
                c.queue(&P::health(20.0, food));
                c.flush().await;
                continue;
            }
            _ = beat.tick() => {
                keep_alive += 1;
                if let Some(t) = &mut game_time {
                    *t += 5;
                    c.queue(&P::time(*t));
                }
                c.send(&P::keep_alive(keep_alive)).await;
                // a killed mob's body goes one second after its death event
                let mut gone = Vec::new();
                died.retain(|&(id, t)| {
                    let done = t.elapsed() >= Duration::from_secs(1);
                    if done {
                        gone.push(id);
                    }
                    !done
                });
                for id in gone {
                    c.send(&P::destroy(id)).await;
                }
                continue;
            }
        };
        let Some(p) = p else { break };
        let (pname, pkt) = P::decode(&p);
        log.packets.push(pname);
        let mut seq_ack = |seq: Option<i32>, c: &mut Conn, log: &mut Log| {
            if let Some(s) = seq {
                if s <= last_seq {
                    log.bad_sequences.push(s);
                }
                last_seq = s;
                if let Some(a) = P::ack(s) {
                    c.queue(&a);
                }
            }
        };
        match pkt {
            In::Chat(text) => {
                log.chats.push(text.clone());
                match text.as_str() {
                    "/tp" => {
                        teleport += 1;
                        c.queue(&P::position([sx + 3.0, sy, sz], 90.0, teleport));
                    }
                    "/setback" => {
                        // back to the last position the client sent, like a movement check
                        teleport += 1;
                        c.queue(&P::position(log.pos, 0.0, teleport));
                    }
                    "/setback old" => {
                        // back to a position sent 6 packets ago (a lagging movement check)
                        teleport += 1;
                        let k = sent.len().saturating_sub(6);
                        c.queue(&P::position(sent[k], 0.0, teleport));
                    }
                    "/pickup" => {
                        for &(id, _) in &setup.orbs {
                            c.queue(&P::collect(id, PLAYER));
                            c.queue(&P::destroy(id));
                        }
                    }
                    "/spawn" => c.queue(&P::spawn_mob(88, "pig", [9.5, 64.0, 9.5])),
                    "/swing" => {
                        for &(id, ..) in &setup.mobs {
                            c.queue(&P::swing(id));
                        }
                    }
                    "/cooldown" => {
                        if let Some(p) = P::cooldown("ender_pearl", 20) {
                            c.queue(&p);
                        }
                    }
                    "/die" => c.queue(&P::health(0.0, 20)),
                    // a respawn without a death (like a dimension change)
                    "/respawn" => {
                        teleport += 1;
                        c.queue(&P::respawn());
                        let w = setup.spawn;
                        queue_world::<P>(&mut c, &blocks, &inv, w, teleport, game_time);
                    }
                    // into a world whose game time is far behind, or far ahead
                    "/younger" | "/older" => {
                        teleport += 1;
                        game_time = Some(if text == "/older" { 9_000_000 } else { 10 });
                        c.queue(&P::respawn());
                        let w = setup.spawn;
                        queue_world::<P>(&mut c, &blocks, &inv, w, teleport, game_time);
                    }
                    "/hungry" => {
                        food = 10;
                        c.queue(&P::health(20.0, food));
                    }
                    "/full" => {
                        food = 20;
                        c.queue(&P::health(20.0, food));
                    }
                    "/go" => walking = Some((tokio::time::Instant::now(), 0)),
                    "/border" => c.queue(&P::border()),
                    "/vanish" => {
                        for &(id, ..) in &setup.mobs {
                            c.queue(&P::destroy(id));
                        }
                    }
                    "/title" => {
                        for p in P::titles() {
                            c.queue(&p);
                        }
                    }
                    t if t.starts_with('/') => {
                        c.queue(&P::chat(&format!("pong {}", &t[1..])));
                    }
                    t => c.queue(&P::chat(&format!("<{name}> {t}"))),
                }
                c.flush().await;
            }
            In::Dig { status, pos, seq } => {
                log.digs.push((status, pos));
                seq_ack(seq, &mut c, &mut log);
                let at = [pos.x, pos.y, pos.z];
                if status == 0 {
                    if let Some(&(_, lit)) = setup.dig_starts.iter().find(|d| d.0 == at) {
                        blocks.insert(at, lit);
                        c.queue(&P::block_change(pos, P::state(lit)));
                    }
                    if setup.unload_on_dig {
                        c.queue(&P::unload(pos.x >> 4, pos.z >> 4));
                    }
                }
                if status == 2 || (status == 0 && seq.is_some() && instant(&blocks, pos)) {
                    let left = setup.dig_leaves.iter().find(|d| d.0 == at);
                    let left = left.map_or("air", |d| d.1);
                    blocks.insert(at, left);
                    c.queue(&P::block_change(pos, P::state(left)));
                }
                c.flush().await;
            }
            In::Place { pos, face, seq } => {
                log.places.push((pos, face));
                tokio::time::sleep(setup.lag).await;
                if setup.refuse {
                    // vanilla sends both blocks after every click on a block
                    for p in [pos, offset(pos, face)] {
                        let name = blocks.get(&[p.x, p.y, p.z]).unwrap_or(&"air");
                        c.queue(&P::block_change(p, P::state(name)));
                    }
                    seq_ack(seq, &mut c, &mut log);
                    c.queue(&P::items(0, &inv));
                    c.flush().await;
                    continue;
                }
                seq_ack(seq, &mut c, &mut log);
                let held_item = inv[36 + held as usize].map(|(n, _)| n);
                let (sign_item, sign_block) = P::sign_names();
                if blocks.get(&[pos.x, pos.y, pos.z]) == Some(&P::bed_block()) {
                    // a bed at night with no monsters near: the player sleeps
                    log.sleeps.push(Some(pos));
                    c.queue(&P::sleep(Some(pos)));
                } else if held_item == Some(sign_item) {
                    // vanilla places the sign, then opens its editor
                    let t = offset(pos, face);
                    blocks.insert([t.x, t.y, t.z], sign_block);
                    c.queue(&P::block_change(t, P::state(sign_block)));
                    c.queue(&P::open_sign(t));
                } else if let Some((cp, items)) = &setup.chest
                    && *cp == [pos.x, pos.y, pos.z]
                {
                    c.queue(&P::open_menu(1, setup.menu));
                    if !setup.contents_late.is_zero() {
                        c.flush().await;
                        tokio::time::sleep(setup.contents_late).await;
                    }
                    let n = setup.menu.slots();
                    let mut w: Vec<Item> = vec![None; n + 36];
                    for &(s, n, k) in items {
                        w[s] = Some((n, k));
                    }
                    // the player's main (window 0 slots 9..=35) and hotbar (36..=44) follow
                    w[n..].copy_from_slice(&inv[9..45]);
                    c.queue(&P::items(1, &w));
                } else if let Some((item, _)) = inv[36 + held as usize]
                    && item.ends_with("_slab")
                    && blocks.get(&[pos.x, pos.y, pos.z]) == Some(&item)
                {
                    // a slab clicked with its own kind merges in place (a double slab; a
                    // stand-in block here)
                    blocks.insert([pos.x, pos.y, pos.z], "stone");
                    c.queue(&P::block_change(pos, P::state("stone")));
                } else if let Some((item, _)) = inv[36 + held as usize]
                    && block_item(item)
                {
                    let t = offset(pos, face);
                    blocks.insert([t.x, t.y, t.z], item);
                    c.queue(&P::block_change(t, P::state(item)));
                }
                c.flush().await;
            }
            In::UseItem { seq } => {
                log.uses += 1;
                if std::mem::take(&mut flags_due)
                    && let Some(p) = P::no_use_flags()
                {
                    c.queue(&p);
                }
                tokio::time::sleep(setup.lag).await;
                if setup.refuse {
                    for (&[x, y, z], name) in &blocks {
                        if *name == "water" {
                            let p = BlockPos::new(x, y, z);
                            c.queue(&P::block_change(p, P::state(name)));
                        }
                    }
                    seq_ack(seq, &mut c, &mut log);
                    c.queue(&P::items(0, &inv));
                    c.flush().await;
                    continue;
                }
                seq_ack(seq, &mut c, &mut log);
                if inv[36 + held as usize].is_some_and(|(n, _)| n == "bucket") {
                    // vanilla's bucket traces the liquid from the look; here: always water
                    inv[36 + held as usize] = Some(("water_bucket", 1));
                    c.queue(&P::items(0, &inv));
                }
                if inv[36 + held as usize].is_some_and(|(n, _)| n == "fishing_rod") {
                    // a cast throws the bobber, the next use reels it in
                    if bobber {
                        log.reeled.push(bitten);
                        fate = None;
                        c.queue(&P::destroy(BOBBER));
                    } else {
                        c.queue(&P::bobber(BOBBER, PLAYER, BOBBER_AT));
                        bitten = false;
                        fate = catches.next().map(|f| {
                            let ms = match f {
                                Catch::Bite(ms) | Catch::Lost(ms) => ms,
                            };
                            (tokio::time::Instant::now() + Duration::from_millis(ms), f)
                        });
                    }
                    bobber = !bobber;
                }
                if food < 20
                    && eaten.is_none()
                    && inv[36 + held as usize].is_some_and(|(n, _)| n == "bread")
                {
                    eaten = Some(tokio::time::Instant::now() + Duration::from_millis(32 * 50));
                }
                c.flush().await;
            }
            In::Attack(target) => {
                let mob = setup.mobs.iter().find(|m| m.0 == target);
                let n = hits.entry(target).or_default();
                let dead = mob.is_some_and(|m| *n >= m.3);
                log.attacks.push((target, dead));
                if let Some(m) = mob
                    && !dead
                {
                    *n += 1;
                    if *n >= m.3 {
                        c.send(&P::status(target, 3)).await;
                        died.push((target, std::time::Instant::now()));
                    }
                }
            }
            In::Interact(target) => {
                log.interacts.push(target);
                let mount = setup
                    .mobs
                    .iter()
                    .any(|m| m.0 == target && matches!(m.1, "pig" | "horse" | "camel"));
                if mount && seat.is_none() {
                    seat = Some(target);
                    log.rides.push(target);
                    if setup.seat_teleports {
                        teleport += 1;
                        c.send(&P::position(log.pos, 0.0, teleport)).await;
                        tokio::time::sleep(Duration::from_millis(120)).await;
                    }
                    c.send(&P::seat(Some(target), target)).await;
                }
            }
            In::Sneak => {
                if let Some(v) = seat.take() {
                    log.rides.push(-1);
                    c.send(&P::seat(None, v)).await;
                }
            }
            In::Held(s) => {
                held = s;
                log.held.push(s);
            }
            In::Click {
                window,
                slot,
                button,
                mode,
                action,
            } => {
                log.clicks.push((window, slot, button, mode));
                if let Some(p) = P::confirm(window as u8, action) {
                    c.send(&p).await;
                }
            }
            In::Move { pos, look } => {
                if let Some(p) = pos {
                    log.pos = p;
                    sent.push(p);
                }
                if let Some(l) = look {
                    log.look = l;
                }
            }
            In::TabComplete { id, text } => {
                log.chats.push(format!("tab {text}"));
                let matches: &[&str] = match (text.as_str(), id) {
                    ("/ti", None) => &["/time", "/title"],
                    ("/ti", Some(_)) => &["time", "title"],
                    _ => &[],
                };
                c.send(&P::tab_answer(id, matches)).await;
            }
            In::Sign { pos, lines } => log.signs.push((pos, lines)),
            In::Book { sign, body } => log.books.push((sign, body)),
            In::RideJump(boost) => log.jumps.push(boost),
            In::LeaveBed => {
                if let Some(Some(_)) = log.sleeps.last() {
                    log.sleeps.push(None);
                    c.send(&P::sleep(None)).await;
                }
            }
            In::Respawn => {
                log.respawns += 1;
                teleport += 1;
                c.queue(&P::respawn());
                let w = setup.spawn;
                queue_world::<P>(&mut c, &blocks, &inv, w, teleport, game_time);
                c.queue(&P::health(20.0, 20));
                c.flush().await;
            }
            In::Other => {}
        }
    }
    log.blocks = blocks;
    log
}

/// The chunks, the inventory and the position of a join or a respawn.
fn queue_world<P: Proto>(
    c: &mut Conn,
    blocks: &HashMap<[i32; 3], &'static str>,
    inv: &[Item],
    spawn: [f64; 3],
    teleport: i32,
    time: Option<i64>,
) {
    let state = |p: [i32; 3]| blocks.get(&p).map_or(0, |n| P::state(n));
    for cx in -1..=1 {
        for cz in -1..=1 {
            c.queue(&P::chunk(cx, cz, &state));
        }
    }
    for p in P::after_chunks(time.unwrap_or(1000)) {
        c.queue(&p);
    }
    c.queue(&P::items(0, inv));
    c.queue(&P::position(spawn, 0.0, teleport));
}

/// Blocks a 26.x client breaks with its start packet alone (none in these tests: dirt and
/// stone take ticks by hand).
fn instant(_blocks: &HashMap<[i32; 3], &'static str>, _pos: BlockPos) -> bool {
    false
}

/// Runs `ext` on version `P` against a fake server built from `setup` until the session ends
/// (the main task returns, by default). Panics after `secs` seconds.
pub async fn run<P: Proto>(setup: Setup, ext: &mut Ext, secs: u64) -> (SessionEnd, Log) {
    run_with::<P>(setup, ext, secs, |c| c).await
}

/// [`run`] with the client's options changed by `options`.
pub async fn run_with<P: Proto>(
    setup: Setup,
    ext: &mut Ext,
    secs: u64,
    options: impl FnOnce(Client) -> Client,
) -> (SessionEnd, Log) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    let client = options(
        Client::new(addr, P::GAME, Account::offline("Helper").unwrap())
            .read_timeout(Duration::from_secs(5))
            .login_timeout(Duration::from_secs(5)),
    );
    let session = async {
        tokio::time::timeout(Duration::from_secs(secs), client.run(ext))
            .await
            .expect("test session timed out")
    };
    let server = async {
        tokio::time::timeout(Duration::from_secs(secs + 5), serve::<P>(l, setup))
            .await
            .expect("server did not end")
    };
    let (end, log): (Result<SessionEnd, ClientError>, Log) = tokio::join!(session, server);
    if !matches!(ext.result(), Some(Ok(()))) {
        eprintln!("server log of the failed session: {log:#?}");
    }
    (end.expect("session failed"), log)
}

/// [`run`] with any behaviour (e.g. one that wraps an [`Ext`] to measure its ticks).
pub async fn run_behavior<P: Proto, B: ghast_client::Behavior>(
    setup: Setup,
    behavior: &mut B,
    secs: u64,
) -> (SessionEnd, Log) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    let client = Client::new(addr, P::GAME, Account::offline("Helper").unwrap())
        .read_timeout(Duration::from_secs(5))
        .login_timeout(Duration::from_secs(5));
    let session = async {
        tokio::time::timeout(Duration::from_secs(secs), client.run(behavior))
            .await
            .expect("test session timed out")
    };
    let server = async {
        tokio::time::timeout(Duration::from_secs(secs + 5), serve::<P>(l, setup))
            .await
            .expect("server did not end")
    };
    let (end, log): (Result<SessionEnd, ClientError>, Log) = tokio::join!(session, server);
    (end.expect("session failed"), log)
}

// ---- chunk encoding shared by the paletted versions ---------------------------------

/// Writes the 4096 states of a section as a paletted container: `min_bits` per entry at
/// least (an indirect palette), `single` = a one-value palette with 0 bits is allowed,
/// `length` = the long array carries its length, `spanning` = entries may cross longs
/// (1.12).
pub fn paletted(
    out: &mut bytes::BytesMut,
    states: &[u32],
    min_bits: u32,
    single: bool,
    length: bool,
    spanning: bool,
) {
    use bytes::BufMut;
    use ghast_protocol::McWrite;
    let mut palette: Vec<u32> = Vec::new();
    for &s in states {
        if !palette.contains(&s) {
            palette.push(s);
        }
    }
    if single && palette.len() == 1 {
        out.put_u8(0);
        out.put_varint(palette[0] as i32);
        if length {
            out.put_varint(0);
        }
        return;
    }
    let need = u32::BITS - (palette.len() as u32 - 1).leading_zeros();
    let bits = need.max(min_bits);
    assert!(bits <= 8, "too many states in one section");
    out.put_u8(bits as u8);
    out.put_varint(palette.len() as i32);
    for &s in &palette {
        out.put_varint(s as i32);
    }
    let mut longs: Vec<u64> = Vec::new();
    if spanning {
        longs.resize((states.len() * bits as usize).div_ceil(64), 0);
        for (i, &s) in states.iter().enumerate() {
            let v = palette.iter().position(|&p| p == s).unwrap() as u64;
            let bit = i * bits as usize;
            longs[bit / 64] |= v << (bit % 64);
            if bit % 64 + bits as usize > 64 {
                longs[bit / 64 + 1] |= v >> (64 - bit % 64);
            }
        }
    } else {
        let per = 64 / bits as usize;
        longs.resize(states.len().div_ceil(per), 0);
        for (i, &s) in states.iter().enumerate() {
            let v = palette.iter().position(|&p| p == s).unwrap() as u64;
            longs[i / per] |= v << ((i % per) * bits as usize);
        }
    }
    if length {
        out.put_varint(longs.len() as i32);
    }
    for l in longs {
        out.put_u64(l);
    }
}

/// The player's entity data with one optional block position (1.14+: the sleeping position,
/// entry `index` of type `ty`).
pub fn sleep_meta(packet: i32, index: u8, ty: i32, bed: Option<BlockPos>) -> RawPacket {
    use bytes::BufMut;
    use ghast_protocol::McWrite;
    let mut b = bytes::BytesMut::new();
    b.put_varint(PLAYER);
    b.put_u8(index);
    b.put_varint(ty);
    match bed {
        Some(p) => {
            b.put_u8(1);
            let x = (i64::from(p.x) & 0x3ff_ffff) << 38;
            let z = (i64::from(p.z) & 0x3ff_ffff) << 12;
            b.put_i64(x | z | (i64::from(p.y) & 0xfff));
        }
        None => b.put_u8(0),
    }
    b.put_u8(0xff);
    RawPacket::new(packet, b.freeze())
}

/// Entity `id`'s data with one boolean entry (`index`, of type `ty`) set.
pub fn meta_flag(packet: i32, id: i32, index: u8, ty: i32) -> RawPacket {
    use bytes::BufMut;
    use ghast_protocol::McWrite;
    let mut b = bytes::BytesMut::new();
    b.put_varint(id);
    b.put_u8(index);
    b.put_varint(ty);
    b.put_u8(1);
    b.put_u8(0xff);
    RawPacket::new(packet, b.freeze())
}

/// The player's living flags (a byte at `index`), all off.
pub fn living_flags_off(packet: i32, index: u8) -> RawPacket {
    use bytes::BufMut;
    use ghast_protocol::McWrite;
    let mut b = bytes::BytesMut::new();
    b.put_varint(PLAYER);
    b.put_slice(&[index, 0, 0, 0xff]);
    RawPacket::new(packet, b.freeze())
}

/// The 4096 states of the section at `cx, sy, cz` (index `y << 8 | z << 4 | x`).
pub fn section_states(cx: i32, sy: i32, cz: i32, state: &dyn Fn([i32; 3]) -> u32) -> Vec<u32> {
    (0..4096)
        .map(|i| {
            let (x, z, y) = (i & 15, (i >> 4) & 15, i >> 8);
            state([cx * 16 + x, sy * 16 + y, cz * 16 + z])
        })
        .collect()
}
