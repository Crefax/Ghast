//! Plugin channels ([`ghast_client::plugin_channel`]) through the whole client against an in-process
//! fake server: login plugin requests answered with data (1.16.5, 26.x), configuration-state
//! payloads answered before play and queued for the first tick (26.x), play payloads on a listed
//! channel delivered and answered in the tick's order, the register announcements byte for
//! byte, the server's registered channels, and unlisted or malformed payloads left unread
//! (1.8.9, 1.12.2, 1.16.5, 26.1 – 26.3).
// Each version's test uses its own part of the helpers (single-version builds leave the rest).
#![allow(dead_code, unused_imports, unused_macros)]

use std::time::Duration;

use bytes::{BufMut, Bytes, BytesMut};
use ghast_client::connect::TargetAddr;
use ghast_client::plugin_channel::{PluginError, PluginMessage};
use ghast_client::{Account, Behavior, Client, GameVersion, SessionEnd, TickContext};
use ghast_protocol::types::ByteString;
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

    /// The next packet with id `id`.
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

    async fn send_raw(&mut self, p: &RawPacket) {
        self.enc.write_raw(p).unwrap();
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

fn raw<P: ghast_protocol::Packet>(p: &P) -> RawPacket {
    RawPacket::from_packet(p).unwrap()
}

/// A `custom_payload` body: the channel (VarInt-prefixed) and the data.
fn payload(channel: &str, data: &[u8]) -> Bytes {
    let mut b = BytesMut::new();
    b.put_u8(u8::try_from(channel.len()).unwrap());
    b.put_slice(channel.as_bytes());
    b.put_slice(data);
    b.freeze()
}

/// The channel and data of a serverbound `custom_payload` body.
fn split(body: &[u8]) -> (String, Vec<u8>) {
    let n = usize::from(body[0]);
    (
        String::from_utf8(body[1..=n].to_vec()).unwrap(),
        body[n + 1..].to_vec(),
    )
}

// ---- the behaviour ------------------------------------------------------------------------

/// Answers `hello` with `ghast`, tries sends the server would refuse, keeps every message and
/// the server's channels, and leaves on `done`.
struct Answer {
    hello: &'static str,
    long_channel: &'static str,
    got: Vec<(u64, PluginMessage)>,
    first: Option<u64>,
    channels: Vec<String>,
    refused: Vec<PluginError>,
}

impl Answer {
    fn new(hello: &'static str, long_channel: &'static str) -> Self {
        Answer {
            hello,
            long_channel,
            got: Vec::new(),
            first: None,
            channels: Vec::new(),
            refused: Vec::new(),
        }
    }
}

impl Behavior for Answer {
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let tick = ctx.tick();
        self.first.get_or_insert(tick);
        let msgs = ctx.events().plugin_messages().to_vec();
        assert_eq!(ctx.events().plugin_messages_dropped(), 0);
        for m in msgs {
            if m.channel == self.hello && &m.data[..] == b"hi" {
                if let Err(e) = ctx.send_plugin_message(self.long_channel, Bytes::new()) {
                    self.refused.push(e);
                }
                let big = Bytes::from(vec![
                    0u8;
                    ghast_client::plugin_channel::MAX_SERVERBOUND_PAYLOAD
                        + 1
                ]);
                if let Err(e) = ctx.send_plugin_message(self.hello, big) {
                    self.refused.push(e);
                }
                ctx.send_plugin_message(self.hello, b"ghast".to_vec())
                    .unwrap();
            }
            if &m.data[..] == b"done" {
                ctx.disconnect("done");
            }
            self.got.push((tick, m));
        }
        if !ctx.server_channels().is_empty() {
            self.channels = ctx.server_channels().to_vec();
        }
    }
}

// ---- 1.8.9, 1.12.2, 1.16.5 ----------------------------------------------------------------

/// The packets of a legacy version the test needs.
struct Legacy {
    game: GameVersion,
    login_success: fn() -> RawPacket,
    join: fn() -> RawPacket,
    position: fn() -> RawPacket,
    /// The column under the spawn (stone at y 63).
    chunk: fn() -> RawPacket,
    cb_payload: i32,
    sb_payload: i32,
    /// `REGISTER` / `minecraft:register`.
    register: &'static str,
    unregister: &'static str,
    /// The listed channels.
    hello: &'static str,
    other: &'static str,
    /// A channel the server refuses (too long on 1.8 – 1.12, not an id on 1.16.5).
    bad: &'static str,
    /// Login plugin requests (1.16.5): request and answer ids.
    login_plugin: Option<(i32, i32)>,
}

const NAME: &str = "Plugins";

fn v1_8() -> Legacy {
    use ghast_protocol::v1_8::{login, play};
    Legacy {
        game: GameVersion::V1_8_9,
        login_success: || {
            raw(&login::clientbound::Success {
                uuid: ByteString::from(ghast_auth::offline::offline_uuid(NAME).to_string()),
                username: ByteString::from(NAME),
            })
        },
        join: || {
            raw(&play::clientbound::Login {
                entity_id: 42,
                game_mode: 0,
                dimension: 0,
                difficulty: 1,
                max_players: 20,
                level_type: ByteString::from("default"),
                reduced_debug_info: false,
            })
        },
        position: || {
            raw(&play::clientbound::Position {
                x: 8.5,
                y: 64.0,
                z: 8.5,
                yaw: 0.0,
                pitch: 0.0,
                flags: 0,
            })
        },
        chunk: || {
            let mut d = BytesMut::with_capacity(12_544);
            for i in 0..4096 {
                d.put_u16_le(if i >> 8 == 15 { 1 << 4 } else { 0 });
            }
            d.put_bytes(0, 2048);
            d.put_bytes(0xff, 2048);
            d.put_bytes(1, 256);
            raw(&play::clientbound::MapChunk {
                x: 0,
                z: 0,
                ground_up: true,
                bit_map: 1 << 3,
                chunk_data: d.freeze(),
            })
        },
        cb_payload: play::clientbound::id::CUSTOM_PAYLOAD,
        sb_payload: play::serverbound::id::CUSTOM_PAYLOAD,
        register: "REGISTER",
        unregister: "UNREGISTER",
        hello: "Ex|Hello",
        other: "Ex|Other",
        bad: "Example|AVeryLongName",
        login_plugin: None,
    }
}

fn v1_12_2() -> Legacy {
    use ghast_protocol::v1_12_2::{login, play};
    Legacy {
        game: GameVersion::V1_12_2,
        login_success: || {
            raw(&login::clientbound::Success {
                uuid: ByteString::from(ghast_auth::offline::offline_uuid(NAME).to_string()),
                username: ByteString::from(NAME),
            })
        },
        join: || {
            raw(&play::clientbound::Login {
                entity_id: 42,
                game_mode: 0,
                dimension: 0,
                difficulty: 1,
                max_players: 20,
                level_type: ByteString::from("default"),
                reduced_debug_info: false,
            })
        },
        position: || {
            raw(&play::clientbound::Position {
                x: 8.5,
                y: 64.0,
                z: 8.5,
                yaw: 0.0,
                pitch: 0.0,
                flags: 0,
                teleport_id: 1,
            })
        },
        chunk: || {
            let mut d = BytesMut::new();
            d.put_u8(4);
            d.put_u8(2);
            d.put_u8(0);
            d.put_u8(1 << 4);
            d.put_u8(0x80);
            d.put_u8(0x02);
            for w in 0..256 {
                d.put_u64(if w >= 240 { 0x1111_1111_1111_1111 } else { 0 });
            }
            d.put_bytes(0, 2048);
            d.put_bytes(0xff, 2048);
            d.put_bytes(1, 256);
            raw(&play::clientbound::MapChunk {
                x: 0,
                z: 0,
                ground_up: true,
                bit_map: 1 << 3,
                chunk_data: d.freeze(),
                block_entities: Vec::new(),
            })
        },
        cb_payload: play::clientbound::id::CUSTOM_PAYLOAD,
        sb_payload: play::serverbound::id::CUSTOM_PAYLOAD,
        ..v1_8()
    }
}

fn v1_16_5() -> Legacy {
    use ghast_protocol::nbt::RawNbt;
    use ghast_protocol::v1_16_5::{login, play};
    fn empty() -> RawNbt {
        RawNbt::from_bytes(Bytes::from_static(&[10, 0, 0, 0])).unwrap()
    }
    Legacy {
        game: GameVersion::V1_16_5,
        login_success: || {
            raw(&login::clientbound::Success {
                uuid: ghast_auth::offline::offline_uuid(NAME),
                username: ByteString::from(NAME),
            })
        },
        join: || {
            raw(&play::clientbound::Login {
                entity_id: 42,
                is_hardcore: false,
                game_mode: 0,
                previous_game_mode: 255,
                world_names: vec![ByteString::from("minecraft:overworld")],
                dimension_codec: empty(),
                dimension: empty(),
                world_name: ByteString::from("minecraft:overworld"),
                hashed_seed: 0,
                max_players: 20,
                view_distance: 8,
                reduced_debug_info: false,
                enable_respawn_screen: true,
                is_debug: false,
                is_flat: false,
            })
        },
        position: || {
            raw(&play::clientbound::Position {
                x: 8.5,
                y: 64.0,
                z: 8.5,
                yaw: 0.0,
                pitch: 0.0,
                flags: 0,
                teleport_id: 1,
            })
        },
        // A full column without sections (1.16.5 uses the stand-still mover).
        chunk: || {
            raw(&play::clientbound::MapChunk {
                x: 0,
                z: 0,
                ground_up: true,
                bit_map: 0,
                heightmaps: empty(),
                biomes: Some(vec![1; 1024]),
                chunk_data: Bytes::new(),
                block_entities: Vec::new(),
            })
        },
        cb_payload: play::clientbound::id::CUSTOM_PAYLOAD,
        sb_payload: play::serverbound::id::CUSTOM_PAYLOAD,
        register: "minecraft:register",
        unregister: "minecraft:unregister",
        hello: "example:hello",
        other: "example:other",
        bad: "Example:Hello",
        login_plugin: Some((
            login::clientbound::id::LOGIN_PLUGIN_REQUEST,
            login::serverbound::id::LOGIN_PLUGIN_RESPONSE,
        )),
    }
}

/// A login plugin request body: message id, channel, data.
fn login_request(id: u8, channel: &str, data: &[u8]) -> Bytes {
    let mut b = BytesMut::new();
    b.put_u8(id);
    b.put_slice(&payload(channel, data));
    b.freeze()
}

/// The login answer: "understood" with the request's data and `ok` on `velocity:player_info`.
fn login_answer(channel: &str, data: &[u8]) -> Option<Vec<u8>> {
    (channel == "velocity:player_info").then(|| [data, b"ok"].concat())
}

async fn legacy_session(v: Legacy) {
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.recv().await.unwrap(); // handshake
        c.recv().await.unwrap(); // login start
        if let Some((request, answer)) = v.login_plugin {
            // One request the closure understands, one it does not (vanilla's answer).
            c.send(request, login_request(7, "velocity:player_info", &[1, 2]))
                .await;
            let p = c.next(answer).await;
            assert_eq!(
                &p.body[..],
                &[7, 1, 1, 2, b'o', b'k'],
                "understood with data"
            );
            c.send(request, login_request(8, "other:query", &[3])).await;
            let p = c.next(answer).await;
            assert_eq!(&p.body[..], &[8, 0], "not understood");
        }
        c.send_raw(&(v.login_success)()).await;
        c.send_raw(&(v.join)()).await;
        c.send_raw(&(v.chunk)()).await;
        c.send_raw(&(v.position)()).await;
        // After the join: settings, brand, then our register (byte for byte).
        let mut payloads = Vec::new();
        while payloads.len() < 2 {
            payloads.push(split(&c.next(v.sb_payload).await.body));
        }
        assert_eq!(
            payloads[0].0,
            if v.game == GameVersion::V1_8_9 || v.game == GameVersion::V1_12_2 {
                "MC|Brand"
            } else {
                "minecraft:brand"
            }
        );
        assert_eq!(payloads[1].0, v.register);
        assert_eq!(
            payloads[1].1,
            format!("{}\0{}", v.hello, v.other).into_bytes(),
            "NUL-separated channel list"
        );
        // Unlisted and malformed payloads first (left unread), the server's channels, then the
        // handshake.
        c.queue(v.cb_payload, payload("Unlisted", b"\xff\xff"));
        c.queue(
            v.cb_payload,
            Bytes::from_static(&[0xff, 0xff, 0xff, 0xff, 0xff]),
        );
        c.queue(v.cb_payload, Bytes::from_static(&[40, b'x']));
        c.queue(v.cb_payload, payload(v.register, b"srv:a\0srv:b\0srv:c\0"));
        c.queue(v.cb_payload, payload(v.unregister, b"srv:b"));
        c.queue(v.cb_payload, payload(v.hello, b"hi"));
        c.flush().await;
        let (ch, data) = split(&c.next(v.sb_payload).await.body);
        assert_eq!((ch.as_str(), &data[..]), (v.hello, &b"ghast"[..]));
        c.send(v.cb_payload, payload(v.other, b"done")).await;
        while c.recv().await.is_some() {}
    };
    let cl = Client::new(addr, v.game, Account::offline(NAME).unwrap())
        .read_timeout(Duration::from_secs(5))
        .login_timeout(Duration::from_secs(5))
        // The register channel is listed to read the server's registrations: it is delivered
        // but never announced as one of ours (the list above stays `hello\0other`).
        .plugin_channels([v.hello, v.register, v.other])
        .register_plugin_channels(true)
        .on_login_plugin_request(login_answer);
    let mut b = Answer::new(v.hello, v.bad);
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
    let got: Vec<(&str, &[u8])> = b
        .got
        .iter()
        .map(|(_, m)| (m.channel.as_str(), &m.data[..]))
        .collect();
    assert_eq!(
        got,
        [
            (v.register, &b"srv:a\0srv:b\0srv:c\0"[..]),
            (v.hello, &b"hi"[..]),
            (v.other, &b"done"[..])
        ]
    );
    assert_eq!(b.channels, ["srv:a", "srv:c"]);
    assert_eq!(b.refused.len(), 2, "{:?}", b.refused);
    assert!(matches!(
        b.refused[0],
        PluginError::ChannelTooLong(_) | PluginError::InvalidChannel(_)
    ));
    assert!(matches!(b.refused[1], PluginError::TooLarge(32768)));
}

#[cfg(feature = "v1_8")]
#[tokio::test]
async fn v1_8_play_channels() {
    legacy_session(v1_8()).await;
}

#[cfg(feature = "v1_12_2")]
#[tokio::test]
async fn v1_12_2_play_channels() {
    legacy_session(v1_12_2()).await;
}

#[cfg(feature = "v1_16_5")]
#[tokio::test]
async fn v1_16_5_login_and_play_channels() {
    legacy_session(v1_16_5()).await;
}

/// Without plugin channels nothing changes: no register is sent and a payload on any channel,
/// even a malformed one, is skipped before it is read.
#[cfg(feature = "v1_16_5")]
#[tokio::test]
async fn without_channels_payloads_stay_unread() {
    let v = v1_16_5();
    let (l, addr) = listen().await;
    let server = async {
        let mut c = accept(&l).await;
        c.recv().await.unwrap();
        c.recv().await.unwrap();
        c.send_raw(&(v.login_success)()).await;
        c.send_raw(&(v.join)()).await;
        c.send_raw(&(v.chunk)()).await;
        c.send_raw(&(v.position)()).await;
        c.queue(
            v.cb_payload,
            Bytes::from_static(&[0xff, 0xff, 0xff, 0xff, 0xff]),
        );
        c.queue(v.cb_payload, payload(v.hello, b"hi"));
        c.flush().await;
        let mut sent = Vec::new();
        while let Some(p) = c.recv().await {
            if p.id == v.sb_payload {
                sent.push(split(&p.body).0);
            }
        }
        assert_eq!(sent, ["minecraft:brand"], "vanilla sends only its brand");
    };
    struct Quiet(u32);
    impl Behavior for Quiet {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            assert!(ctx.events().plugin_messages().is_empty());
            assert!(ctx.server_channels().is_empty());
            self.0 += 1;
            if self.0 == 10 {
                ctx.disconnect("done");
            }
        }
    }
    let cl = Client::new(addr, v.game, Account::offline(NAME).unwrap())
        .read_timeout(Duration::from_secs(5))
        .login_timeout(Duration::from_secs(5));
    let mut quiet = Quiet(0);
    let (end, ()) = tokio::join!(cl.run(&mut quiet), server);
    assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
}

// ---- 26.x -------------------------------------------------------------------------------

#[cfg(any(feature = "v26_1", feature = "v26_2", feature = "v26_3"))]
#[path = "support/capture.rs"]
mod capture;

#[cfg(any(feature = "v26_1", feature = "v26_2", feature = "v26_3"))]
mod modern {
    use super::*;
    use crate::capture::{Record, records};
    use ghast_protocol::codec::Reader;

    #[derive(Clone, Copy)]
    pub(super) struct Ids {
        game: GameVersion,
        fixture: &'static [u8],
        login_request: i32,
        login_answer: i32,
        cfg_cb_payload: i32,
        cfg_cb_finish: i32,
        cfg_cb_keep_alive: i32,
        cfg_cb_ping: i32,
        cfg_sb_payload: i32,
        cfg_sb_finish: i32,
        play_cb_payload: i32,
        play_sb_payload: i32,
        play_skip: [i32; 5],
        play_sb_player_loaded: i32,
    }

    macro_rules! ids {
        ($proto:ident, $game:expr, $fixture:literal) => {{
            use ghast_protocol::$proto::{configuration, login, play};
            Ids {
                game: $game,
                fixture: include_bytes!(concat!("../../ghast-protocol/tests/fixtures/", $fixture)),
                login_request: login::clientbound::id::LOGIN_PLUGIN_REQUEST,
                login_answer: login::serverbound::id::LOGIN_PLUGIN_RESPONSE,
                cfg_cb_payload: configuration::clientbound::id::CUSTOM_PAYLOAD,
                cfg_cb_finish: configuration::clientbound::id::FINISH_CONFIGURATION,
                cfg_cb_keep_alive: configuration::clientbound::id::KEEP_ALIVE,
                cfg_cb_ping: configuration::clientbound::id::PING,
                cfg_sb_payload: configuration::serverbound::id::CUSTOM_PAYLOAD,
                cfg_sb_finish: configuration::serverbound::id::FINISH_CONFIGURATION,
                play_cb_payload: play::clientbound::id::CUSTOM_PAYLOAD,
                play_sb_payload: play::serverbound::id::CUSTOM_PAYLOAD,
                play_skip: [
                    play::clientbound::id::KICK_DISCONNECT,
                    play::clientbound::id::START_CONFIGURATION,
                    play::clientbound::id::TRANSFER,
                    play::clientbound::id::KEEP_ALIVE,
                    play::clientbound::id::PING,
                ],
                play_sb_player_loaded: play::serverbound::id::PLAYER_LOADED,
            }
        }};
    }

    /// Login with two plugin requests ahead of the capture's login, the configuration with
    /// payloads, then play with the handshake.
    pub(super) async fn session(ids: Ids) {
        let recs = records(ids.fixture);
        let (l, addr) = listen().await;
        let server = async {
            let mut c = accept(&l).await;
            c.recv().await.unwrap(); // handshake
            c.recv().await.unwrap(); // login start
            c.send(
                ids.login_request,
                login_request(7, "velocity:player_info", &[1, 2]),
            )
            .await;
            let p = c.next(ids.login_answer).await;
            assert_eq!(
                &p.body[..],
                &[7, 1, 1, 2, b'o', b'k'],
                "understood with data"
            );
            c.send(ids.login_request, login_request(8, "other:query", &[3]))
                .await;
            let p = c.next(ids.login_answer).await;
            assert_eq!(&p.body[..], &[8, 0], "not understood");
            replay_login(&mut c, &recs).await;
            // The brand, then our register after the client information.
            let brand = split(&c.next(ids.cfg_sb_payload).await.body);
            assert_eq!(brand.0, "minecraft:brand");
            let reg = split(&c.next(ids.cfg_sb_payload).await.body);
            assert_eq!(reg.0, "minecraft:register");
            assert_eq!(reg.1, b"example:hello\0minecraft:other");
            // The capture's configuration (its brand is unlisted), our payloads in between.
            for r in recs.iter().filter(|r| {
                r.state == 3
                    && r.dir == 0
                    && ![ids.cfg_cb_finish, ids.cfg_cb_keep_alive, ids.cfg_cb_ping]
                        .contains(&r.raw.id)
            }) {
                c.queue(r.raw.id, r.raw.body.clone());
            }
            c.queue(ids.cfg_cb_payload, payload("example:unlisted", b"x"));
            c.queue(ids.cfg_cb_payload, Bytes::from_static(&[0xff, 0xff, 0xff]));
            c.queue(
                ids.cfg_cb_payload,
                payload("minecraft:register", b"srv:a\0srv:b"),
            );
            c.queue(ids.cfg_cb_payload, payload("example:hello", b"cfg"));
            c.flush().await;
            // Answered at once in the configuration state (the invalid answer is dropped).
            let a = split(&c.next(ids.cfg_sb_payload).await.body);
            assert_eq!(a, ("example:hello".to_owned(), b"cfg-answer".to_vec()));
            // Into play.
            c.send(ids.cfg_cb_finish, Bytes::new()).await;
            c.next(ids.cfg_sb_finish).await;
            for r in recs
                .iter()
                .filter(|r| r.state == 4 && r.dir == 0 && !ids.play_skip.contains(&r.raw.id))
            {
                c.queue(r.raw.id, r.raw.body.clone());
            }
            c.flush().await;
            // The play register (after the first join), then the handshake.
            let mut sent = Vec::new();
            loop {
                let p = c.recv().await.expect("client closed");
                if p.id == ids.play_sb_payload {
                    sent.push(split(&p.body));
                } else if p.id == ids.play_sb_player_loaded {
                    break;
                }
            }
            assert_eq!(
                sent,
                [(
                    "minecraft:register".to_owned(),
                    b"example:hello\0minecraft:other".to_vec()
                )]
            );
            c.queue(ids.play_cb_payload, payload("example:unlisted", b"y"));
            c.queue(
                ids.play_cb_payload,
                payload("minecraft:unregister", b"srv:a"),
            );
            c.queue(ids.play_cb_payload, payload("example:hello", b"hi"));
            c.flush().await;
            let (ch, data) = split(&c.next(ids.play_sb_payload).await.body);
            assert_eq!((ch.as_str(), &data[..]), ("example:hello", &b"ghast"[..]));
            c.send(ids.play_cb_payload, payload("minecraft:other", b"done"))
                .await;
            while c.recv().await.is_some() {}
        };
        let cl = Client::new(addr, ids.game, Account::offline("KeepAlive").unwrap())
            .read_timeout(Duration::from_secs(10))
            .login_timeout(Duration::from_secs(10))
            .plugin_channels(["example:hello", "other"])
            .register_plugin_channels(true)
            .on_login_plugin_request(login_answer)
            .on_configuration_payload(|m| {
                assert_eq!(m.channel, "example:hello");
                vec![
                    PluginMessage::new("Bad Channel", Bytes::new()),
                    PluginMessage::new("example:hello", &b"cfg-answer"[..]),
                ]
            });
        let mut b = Answer::new("example:hello", "Bad:Channel");
        let (end, ()) = tokio::join!(cl.run(&mut b), server);
        assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
        let got: Vec<(&str, &[u8])> = b
            .got
            .iter()
            .map(|(_, m)| (m.channel.as_str(), &m.data[..]))
            .collect();
        assert_eq!(
            got,
            [
                ("example:hello", &b"cfg"[..]),
                ("example:hello", &b"hi"[..]),
                ("minecraft:other", &b"done"[..]),
            ]
        );
        // The configuration's message came with the first tick.
        assert_eq!(Some(b.got[0].0), b.first);
        assert_eq!(b.channels, ["srv:b"]);
        assert!(matches!(b.refused[0], PluginError::InvalidChannel(_)));
        assert!(matches!(b.refused[1], PluginError::TooLarge(32768)));
    }

    /// Counts the first tick's plugin messages and drops, then quits.
    #[derive(Default)]
    struct Flood {
        got: usize,
        dropped: usize,
    }

    impl Behavior for Flood {
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            self.got += ctx.events().plugin_messages().len();
            self.dropped += ctx.events().plugin_messages_dropped();
            if self.got > 0 {
                ctx.disconnect("done");
            }
        }
    }

    /// A server that floods a listed channel in the configuration state: 256 payloads wait for
    /// the first tick, the rest are counted as dropped.
    pub(super) async fn configuration_flood(ids: Ids) {
        let recs = records(ids.fixture);
        let (l, addr) = listen().await;
        let server = async {
            let mut c = accept(&l).await;
            c.recv().await.unwrap(); // handshake
            c.recv().await.unwrap(); // login start
            replay_login(&mut c, &recs).await;
            for r in recs.iter().filter(|r| {
                r.state == 3
                    && r.dir == 0
                    && ![ids.cfg_cb_finish, ids.cfg_cb_keep_alive, ids.cfg_cb_ping]
                        .contains(&r.raw.id)
            }) {
                c.queue(r.raw.id, r.raw.body.clone());
            }
            for i in 0..1000u32 {
                c.queue(
                    ids.cfg_cb_payload,
                    payload("example:hello", &i.to_be_bytes()),
                );
            }
            c.queue(ids.cfg_cb_finish, Bytes::new());
            c.flush().await;
            c.next(ids.cfg_sb_finish).await;
            for r in recs
                .iter()
                .filter(|r| r.state == 4 && r.dir == 0 && !ids.play_skip.contains(&r.raw.id))
            {
                c.queue(r.raw.id, r.raw.body.clone());
            }
            c.flush().await;
            while c.recv().await.is_some() {}
        };
        let cl = Client::new(addr, ids.game, Account::offline("KeepAlive").unwrap())
            .read_timeout(Duration::from_secs(10))
            .login_timeout(Duration::from_secs(10))
            .plugin_channels(["example:hello"]);
        let mut b = Flood::default();
        let (end, ()) = tokio::join!(cl.run(&mut b), server);
        assert!(matches!(end, Ok(SessionEnd::Quit(_))), "{end:?}");
        assert_eq!((b.got, b.dropped), (256, 1000 - 256));
    }

    #[cfg(feature = "v26_1")]
    #[tokio::test]
    async fn v26_1_configuration_flood() {
        configuration_flood(ids!(v26_1, GameVersion::V26_1, "capture_26_1_2.bin.zz")).await;
    }

    /// The capture's login (with its compression) up to the client's `login_acknowledged`.
    async fn replay_login(c: &mut Conn, recs: &[Record]) {
        for r in recs.iter().filter(|r| r.state == 2 && r.dir == 0) {
            c.send(r.raw.id, r.raw.body.clone()).await;
            if r.raw.id == 0x03 {
                let t = Reader::new(&r.raw.body).read_varint().unwrap();
                c.enc.set_compression(t);
                c.dec.set_compression(t);
            }
        }
        c.next(0x03).await;
    }

    #[cfg(feature = "v26_1")]
    #[tokio::test]
    async fn v26_1_login_configuration_and_play_channels() {
        session(ids!(v26_1, GameVersion::V26_1, "capture_26_1_2.bin.zz")).await;
    }

    #[cfg(feature = "v26_3")]
    #[tokio::test]
    async fn v26_3_login_configuration_and_play_channels() {
        session(ids!(v26_3, GameVersion::V26_3, "capture_26_3.bin.zz")).await;
    }
}
