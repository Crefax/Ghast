//! Map items ([`ghast_client::maps`]) through the whole client against an in-process fake
//! server: after the join the server sends the oracle's map packets
//! (`tests/golden/<version>/map_data.jsonl.gz`, bodies written by the real packet), and the
//! behaviour must see each map change once with the colour bytes the real client holds
//! (1.8.9 and 26.1).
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

#[cfg(feature = "v1_8")]
#[tokio::test]
async fn v1_8_9_maps_through_the_client() {
    use ghast_protocol::types::ByteString;
    use ghast_protocol::v1_8::{login, play};
    let packets = golden("1.8.9");
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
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
        // The first movement packet: the client plays. Then the maps, two per flush.
        c.next(play::serverbound::id::POSITION_LOOK).await;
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

#[cfg(feature = "v26_1")]
#[path = "support/capture.rs"]
mod capture;

#[cfg(feature = "v26_1")]
#[tokio::test]
async fn v26_1_maps_through_the_client() {
    use capture::records;
    use ghast_protocol::codec::Reader;
    use ghast_protocol::v26_1::{configuration, play};
    let recs = records(include_bytes!(
        "../../ghast-protocol/tests/fixtures/capture_26_1_2.bin.zz"
    ));
    let packets = golden("26.1");
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.recv().await.unwrap(); // handshake
        c.recv().await.unwrap(); // login start
        // The capture's login (with its compression) up to the client's `login_acknowledged`.
        for r in recs.iter().filter(|r| r.state == 2 && r.dir == 0) {
            c.send(r.raw.id, r.raw.body.clone()).await;
            if r.raw.id == 0x03 {
                let t = Reader::new(&r.raw.body).read_varint().unwrap();
                c.enc.set_compression(t);
                c.dec.set_compression(t);
            }
        }
        c.next(0x03).await;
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
        // The level loaded: the client plays. Then the maps, two per flush.
        c.next(play::serverbound::id::PLAYER_LOADED).await;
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
