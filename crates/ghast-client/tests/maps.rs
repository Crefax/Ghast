//! Map items ([`ghast_client::maps`]) through the whole client against an in-process fake
//! server: after the join the server sends the oracle's map packets
//! (`tests/golden/<version>/map_data.jsonl.gz`, bodies written by the real packet), and the
//! behaviour must see each map change once with the colour bytes the real client holds
//! (1.8.9 and 26.1). Then the maps item frames show (1.8.9 and 26.4): a frame set to a map,
//! another item, another map, emptied and set again.
#![allow(dead_code, unused_imports)] // parts unused with some version features off

use std::io::{BufRead, BufReader};
use std::time::Duration;

use bytes::{BufMut, Bytes, BytesMut};
use ghast_client::connect::TargetAddr;
use ghast_client::{Account, Behavior, Client, GameVersion, Interests, SessionEnd, TickContext};
use ghast_protocol::{FrameDecoder, FrameEncoder, RawPacket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// ---- the fake server --------------------------------------------------------------------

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
            let mut buf = [0u8; 8192];
            let n = tokio::time::timeout(Duration::from_secs(5), self.stream.read(&mut buf))
                .await
                .expect("client went quiet")
                .ok()?;
            if n == 0 {
                return None;
            }
            self.dec.push(&buf[..n]);
        }
    }

    async fn next(&mut self, id: i32) -> RawPacket {
        loop {
            let p = self.recv().await.expect("client closed");
            if p.id == id {
                return p;
            }
        }
    }

    fn queue(&mut self, id: i32, body: Bytes) {
        self.enc.write_raw(&RawPacket::new(id, body)).unwrap();
    }

    async fn flush(&mut self) {
        let out = self.enc.take();
        self.stream.write_all(&out).await.unwrap();
    }

    async fn send(&mut self, id: i32, body: Bytes) {
        self.queue(id, body);
        self.flush().await;
    }
}

async fn listen() -> (TcpListener, TargetAddr) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    (l, addr)
}

async fn accept(l: &TcpListener) -> Conn {
    let (stream, _) = l.accept().await.unwrap();
    Conn {
        stream,
        dec: FrameDecoder::new(),
        enc: FrameEncoder::new(),
    }
}

// ---- the goldens ---------------------------------------------------------------------------

/// The golden's packets: (body, map id, FNV-1a 64 of the map's colours after it).
fn golden(dir: &str) -> Vec<(Bytes, i32, String)> {
    let path = format!(
        "{}/../../tests/golden/{dir}/map_data.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(&l.unwrap()).unwrap())
        .filter(|l| l["type"] == "packet")
        .map(|l| {
            let hex = l["body"].as_str().unwrap();
            let body: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            (
                Bytes::from(body),
                i32::try_from(l["map"].as_i64().unwrap()).unwrap(),
                l["colors_fnv"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn fnv(b: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &x in b {
        h ^= u64::from(x);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:x}")
}

// ---- the behaviour ------------------------------------------------------------------------

/// Asks for maps, records every change (map id, colour hash) and leaves once `last` holds the
/// expected colours.
struct Watch {
    last: (i32, String),
    seen: Vec<(i32, String)>,
}

impl Behavior for Watch {
    fn interests(&self) -> Interests {
        Interests::MAPS
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let maps = ctx.maps().expect("maps kept with the interest");
        for &id in ctx.events().maps() {
            self.seen.push((id, fnv(maps.get(id).unwrap().colors())));
        }
        if maps
            .get(self.last.0)
            .is_some_and(|m| fnv(m.colors()) == self.last.1)
        {
            ctx.disconnect("done");
        }
    }
}

/// Runs the client against `server` until the behaviour has the last golden map, then checks
/// what it saw: every map of the golden, the last state of each.
async fn run(
    game: GameVersion,
    addr: TargetAddr,
    packets: &[(Bytes, i32, String)],
    server: impl std::future::Future<Output = ()>,
) {
    let (_, id, hash) = packets.last().unwrap();
    let mut b = Watch {
        last: (*id, hash.clone()),
        seen: Vec::new(),
    };
    let cl = Client::new(addr, game, Account::offline("Maps").unwrap())
        .read_timeout(Duration::from_secs(10))
        .login_timeout(Duration::from_secs(10));
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
    // Packets of one tick are merged per map: compare the last state of each map seen.
    for (id, hash) in &b.seen {
        let expected = packets
            .iter()
            .filter(|p| p.1 == *id)
            .map(|p| &p.2)
            .collect::<Vec<_>>();
        assert!(expected.contains(&hash), "{game:?} map {id}: {hash}");
    }
    let mut ids: Vec<i32> = b.seen.iter().map(|s| s.0).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut want: Vec<i32> = packets.iter().map(|p| p.1).collect();
    want.sort_unstable();
    want.dedup();
    assert_eq!(ids, want, "{game:?}: every map reported");
}

// ---- 1.8.9 ------------------------------------------------------------------------------------

/// Accepts the 1.8.9 client and joins it (a stone column under the spawn) until its first
/// movement packet: the client plays.
#[cfg(feature = "v1_8")]
async fn join_v1_8(l: &TcpListener) -> Conn {
    use ghast_protocol::types::ByteString;
    use ghast_protocol::v1_8::{login, play};
    {
        let mut c = accept(l).await;
        c.recv().await.unwrap(); // handshake
        c.recv().await.unwrap(); // login start
        let success = RawPacket::from_packet(&login::clientbound::Success {
            uuid: ByteString::from(ghast_auth::offline::offline_uuid("Maps").to_string()),
            username: ByteString::from("Maps"),
        })
        .unwrap();
        c.send(success.id, success.body).await;
        let join = RawPacket::from_packet(&play::clientbound::Login {
            entity_id: 42,
            game_mode: 0,
            dimension: 0,
            difficulty: 1,
            max_players: 20,
            level_type: ByteString::from("default"),
            reduced_debug_info: false,
        })
        .unwrap();
        c.queue(join.id, join.body);
        // The column under the spawn (stone at y 63).
        let mut d = BytesMut::with_capacity(12_544);
        for i in 0..4096 {
            d.put_u16_le(if i >> 8 == 15 { 1 << 4 } else { 0 });
        }
        d.put_bytes(0, 2048);
        d.put_bytes(0xff, 2048);
        d.put_bytes(1, 256);
        let chunk = RawPacket::from_packet(&play::clientbound::MapChunk {
            x: 0,
            z: 0,
            ground_up: true,
            bit_map: 1 << 3,
            chunk_data: d.freeze(),
        })
        .unwrap();
        c.queue(chunk.id, chunk.body);
        let pos = RawPacket::from_packet(&play::clientbound::Position {
            x: 8.5,
            y: 64.0,
            z: 8.5,
            yaw: 0.0,
            pitch: 0.0,
            flags: 0,
        })
        .unwrap();
        c.queue(pos.id, pos.body);
        c.flush().await;
        // The first movement packet: the client plays.
        c.next(play::serverbound::id::POSITION_LOOK).await;
        c
    }
}

#[cfg(feature = "v1_8")]
#[tokio::test]
async fn v1_8_9_maps_through_the_client() {
    use ghast_protocol::v1_8::play;
    let packets = golden("1.8.9");
    let (l, addr) = listen().await;
    let server = async {
        let mut c = join_v1_8(&l).await;
        // The maps, two per flush.
        for pair in packets.chunks(2) {
            for (body, _, _) in pair {
                c.queue(play::clientbound::id::MAP, body.clone());
            }
            c.flush().await;
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        while c.recv().await.is_some() {}
    };
    run(GameVersion::V1_8_9, addr, &packets, server).await;
}

// ---- 26.1 -------------------------------------------------------------------------------------

#[cfg(any(feature = "v26_1", feature = "v26_4"))]
#[path = "support/capture.rs"]
mod capture;

/// Accepts a 26.x client and replays a real server session (`recs`, of the protocol module
/// `$proto`) until the client's `player_loaded`: the client plays.
#[allow(unused_macros)] // unused without a 26.x version feature
macro_rules! join_modern {
    // `late`: the capture's compression starts after `login_success` (26.4's capture, as
    // `support/capture.rs`'s `login_778` replays it), else at once.
    ($proto:ident, $l:expr, $recs:expr, $late:expr) => {{
        use ghast_protocol::codec::Reader;
        use ghast_protocol::$proto::{configuration, play};
        let recs = $recs;
        let mut c = accept($l).await;
        c.recv().await.unwrap(); // handshake
        c.recv().await.unwrap(); // login start
        // The capture's login (with its compression) up to the client's `login_acknowledged`.
        let mut threshold = None;
        for r in recs.iter().filter(|r| r.state == 2 && r.dir == 0) {
            c.send(r.raw.id, r.raw.body.clone()).await;
            if r.raw.id == 0x03 {
                let t = Reader::new(&r.raw.body).read_varint().unwrap();
                threshold = Some(t);
                if !$late {
                    c.enc.set_compression(t);
                    c.dec.set_compression(t);
                }
            }
            if $late && r.raw.id == 0x02 {
                c.enc.set_compression(threshold.expect("compression first"));
            }
        }
        c.next(0x03).await;
        if $late {
            c.dec.set_compression(threshold.unwrap());
        }
        let cfg = &configuration::clientbound::id::FINISH_CONFIGURATION;
        for r in recs.iter().filter(|r| {
            r.state == 3
                && r.dir == 0
                && ![
                    *cfg,
                    configuration::clientbound::id::KEEP_ALIVE,
                    configuration::clientbound::id::PING,
                ]
                .contains(&r.raw.id)
        }) {
            c.queue(r.raw.id, r.raw.body.clone());
        }
        c.flush().await;
        c.send(*cfg, Bytes::new()).await;
        c.next(configuration::serverbound::id::FINISH_CONFIGURATION)
            .await;
        let skip = [
            play::clientbound::id::KICK_DISCONNECT,
            play::clientbound::id::START_CONFIGURATION,
            play::clientbound::id::TRANSFER,
            play::clientbound::id::KEEP_ALIVE,
            play::clientbound::id::PING,
        ];
        for r in recs
            .iter()
            .filter(|r| r.state == 4 && r.dir == 0 && !skip.contains(&r.raw.id))
        {
            c.queue(r.raw.id, r.raw.body.clone());
        }
        c.flush().await;
        // The level loaded: the client plays.
        c.next(play::serverbound::id::PLAYER_LOADED).await;
        c
    }};
}

#[cfg(feature = "v26_1")]
#[tokio::test]
async fn v26_1_maps_through_the_client() {
    use ghast_protocol::v26_1::play;
    let recs = capture::records(include_bytes!(
        "../../ghast-protocol/tests/fixtures/capture_26_1_2.bin.zz"
    ));
    let packets = golden("26.1");
    let (l, addr) = listen().await;
    let server = async {
        let mut c = join_modern!(v26_1, &l, &recs, false);
        // The maps, two per flush.
        for pair in packets.chunks(2) {
            for (body, _, _) in pair {
                c.queue(play::clientbound::id::MAP, body.clone());
            }
            c.flush().await;
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        while c.recv().await.is_some() {}
    };
    run(GameVersion::V26_1, addr, &packets, server).await;
}

// ---- maps in item frames ----------------------------------------------------------------------

/// The frame's entity id in the frame tests.
const FRAME: i32 = 900;

/// Watches entity [`FRAME`]: records each change of the map it shows (from its first map on),
/// checks the first map's rotation, facing and pixels, and leaves after `want` changes.
struct Frames {
    want: usize,
    seen: Vec<Option<i32>>,
    /// The first map's (rotation, facing) and whether its pixels were there with it.
    first: Option<(Option<i32>, Option<u8>, bool)>,
}

impl Behavior for Frames {
    fn interests(&self) -> Interests {
        Interests::ENTITIES | Interests::MAPS
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let Some(e) = ctx.entities().and_then(|es| es.get(FRAME)) else {
            return;
        };
        let map = e.framed_map();
        if self.seen.is_empty() && map.is_none() {
            return;
        }
        if self.first.is_none() {
            let pixels = map.is_some_and(|id| ctx.maps().is_some_and(|m| m.get(id).is_some()));
            self.first = Some((e.frame_rotation(), e.frame_facing(), pixels));
        }
        if self.seen.last() != Some(&map) {
            self.seen.push(map);
        }
        if self.seen.len() == self.want {
            ctx.disconnect("done");
        }
    }
}

/// Runs the client against `server`, which spawns frame [`FRAME`] facing south with map `m1`
/// (rotation 3, its pixels sent first), then sets a non-map item, map `m2`, an empty frame and
/// map `m3`, one step every 250 ms; checks what the behaviour saw.
async fn run_frames(
    game: GameVersion,
    addr: TargetAddr,
    maps: [i32; 3],
    server: impl std::future::Future<Output = ()>,
) {
    let mut b = Frames {
        want: 5,
        seen: Vec::new(),
        first: None,
    };
    let cl = Client::new(addr, game, Account::offline("Maps").unwrap())
        .read_timeout(Duration::from_secs(10))
        .login_timeout(Duration::from_secs(10));
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{game:?}: {end:?}");
    let [m1, m2, m3] = maps;
    assert_eq!(
        b.seen,
        [Some(m1), None, Some(m2), None, Some(m3)],
        "{game:?}"
    );
    assert_eq!(b.first, Some((Some(3), Some(3), true)), "{game:?}");
}

/// The time between the frame steps of [`run_frames`] (several client ticks).
const FRAME_STEP: Duration = Duration::from_millis(250);

#[cfg(feature = "v1_8")]
#[tokio::test]
async fn v1_8_9_framed_maps_through_the_client() {
    use ghast_protocol::v1_8::play::clientbound::id;
    let packets = golden("1.8.9");
    let (map_body, m1, _) = packets[0].clone();
    let (m2, m3) = (m1 + 1, m1 + 2);
    // ENTITY_METADATA: the frame item (slot type 5 at index 8), then the rotation byte (9).
    let meta = |item: Option<(i16, i16)>| {
        let mut b = BytesMut::new();
        b.put_u8(0x80 | (FRAME as u8 & 0x7F)); // VarInt 900
        b.put_u8((FRAME >> 7) as u8);
        b.put_u8((5 << 5) | 8);
        match item {
            Some((id, damage)) => {
                b.put_i16(id);
                b.put_i8(1);
                b.put_i16(damage);
                b.put_u8(0); // no tag
            }
            None => b.put_i16(-1),
        }
        b.put_u8(9);
        b.put_i8(3);
        b.put_u8(0x7F);
        b.freeze()
    };
    let (l, addr) = listen().await;
    let server = async {
        let mut c = join_v1_8(&l).await;
        c.queue(id::MAP, map_body);
        // Object 71 at (8.5, 64.5, 9.03125) (fixed point, 1/32), data 0: facing south.
        let mut s = BytesMut::new();
        s.put_slice(&[0x84, 0x07, 71]);
        for v in [8 * 32 + 16, 64 * 32 + 16, 9 * 32 + 1] {
            s.put_i32(v);
        }
        s.put_slice(&[0, 0]);
        s.put_i32(0);
        c.queue(id::SPAWN_ENTITY, s.freeze());
        c.queue(id::ENTITY_METADATA, meta(Some((358, m1 as i16))));
        c.flush().await;
        for item in [(264, 0), (358, m2 as i16)] {
            tokio::time::sleep(FRAME_STEP).await;
            c.send(id::ENTITY_METADATA, meta(Some(item))).await;
        }
        tokio::time::sleep(FRAME_STEP).await;
        c.send(id::ENTITY_METADATA, meta(None)).await;
        tokio::time::sleep(FRAME_STEP).await;
        c.send(id::ENTITY_METADATA, meta(Some((358, m3 as i16))))
            .await;
        while c.recv().await.is_some() {}
    };
    run_frames(GameVersion::V1_8_9, addr, [m1, m2, m3], server).await;
}

#[cfg(feature = "v26_4")]
#[tokio::test]
async fn v26_4_framed_maps_through_the_client() {
    use ghast_protocol::v26_4::play::clientbound::id;
    use ghast_protocol::v26_4::types::SlotComponentType;
    let recs = capture::records(include_bytes!(
        "../../ghast-protocol/tests/fixtures/capture_26_4.bin.zz"
    ));
    let packets = golden("26.4");
    let (map_body, m1, _) = packets[0].clone();
    let (m2, m3) = (m1 + 1, m1 + 300);
    let frame_ty = ghast_data::v26_4::entity_by_name("item_frame").unwrap().id;
    let filled_map = ghast_data::v26_4::Item::from_name("filled_map")
        .unwrap()
        .id();
    let stone = ghast_data::v26_4::Item::from_name("stone").unwrap().id();
    let varint = |b: &mut BytesMut, v: i32| {
        let mut v = v as u32;
        while v >= 0x80 {
            b.put_u8(v as u8 | 0x80);
            v >>= 7;
        }
        b.put_u8(v as u8);
    };
    // ENTITY_METADATA: ItemFrame.DATA_ITEM (9, stack serializer 7), DATA_ROTATION (10, VarInt).
    let meta = |item: Option<(u16, Option<i32>)>| {
        let mut b = BytesMut::new();
        varint(&mut b, FRAME);
        b.put_slice(&[9, 7]);
        match item {
            Some((id, map)) => {
                b.put_u8(1);
                varint(&mut b, i32::from(id));
                b.put_u8(u8::from(map.is_some())); // added components
                b.put_u8(0); // removed
                if let Some(m) = map {
                    varint(&mut b, SlotComponentType::MAP_ID.0);
                    varint(&mut b, m);
                }
            }
            None => b.put_u8(0),
        }
        b.put_slice(&[10, 1, 3, 0xFF]);
        b.freeze()
    };
    let (l, addr) = listen().await;
    let server = async {
        let mut c = join_modern!(v26_4, &l, &recs, true);
        c.queue(id::MAP, map_body);
        // ClientboundAddEntityPacket: facing south (data 3).
        let mut s = BytesMut::new();
        varint(&mut s, FRAME);
        s.put_u128(0x0F00_0000_0000_4000_8000_0000_0000_0384);
        varint(&mut s, i32::from(frame_ty));
        for v in [8.5_f64, 64.5, 9.03125] {
            s.put_f64(v);
        }
        s.put_slice(&[0, 0, 0, 0]); // no movement, pitch, yaw, head yaw
        varint(&mut s, 3);
        c.queue(id::SPAWN_ENTITY, s.freeze());
        c.queue(id::ENTITY_METADATA, meta(Some((filled_map, Some(m1)))));
        c.flush().await;
        for item in [(stone, None), (filled_map, Some(m2))] {
            tokio::time::sleep(FRAME_STEP).await;
            c.send(id::ENTITY_METADATA, meta(Some(item))).await;
        }
        tokio::time::sleep(FRAME_STEP).await;
        c.send(id::ENTITY_METADATA, meta(None)).await;
        tokio::time::sleep(FRAME_STEP).await;
        c.send(id::ENTITY_METADATA, meta(Some((filled_map, Some(m3)))))
            .await;
        while c.recv().await.is_some() {}
    };
    run_frames(GameVersion::V26_4, addr, [m1, m2, m3], server).await;
}
