//! Keep-alive and the configuration state on 26.1, 26.2 and 26.3, through the whole client
//! against a fake server that replays a real vanilla server session (the captures of
//! `ghast-protocol/tests/fixtures`) and adds its own keep-alives, pings and reconfigurations:
//! the echoed ids in play and in the configuration state, several keep-alives in one read, the
//! keep-alive that arrives together with `start_configuration`, the read timeout between packets
//! in the configuration state (vanilla's 30 s, also while a proxy holds the client there), and a
//! shutdown, a kick or a close during a reconfiguration.
//!
//! The timeout tests run on tokio's paused clock: the 40 s they span pass without waiting.

#![cfg(any(feature = "v26_1", feature = "v26_2", feature = "v26_3"))]

use std::time::Duration;

use bytes::{BufMut, Bytes, BytesMut};
use ghast_client::connect::TargetAddr;
use ghast_client::{Account, Client, ClientError, GameVersion, Idle, SessionEnd};
use ghast_protocol::codec::Reader;
use ghast_protocol::{FrameDecoder, FrameEncoder, RawPacket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The packet ids a test needs, per version.
#[derive(Clone, Copy)]
struct Ids {
    game: GameVersion,
    fixture: &'static [u8],
    cfg_cb_keep_alive: i32,
    cfg_cb_ping: i32,
    cfg_cb_finish: i32,
    cfg_cb_disconnect: i32,
    cfg_sb_keep_alive: i32,
    cfg_sb_finish: i32,
    play_cb_keep_alive: i32,
    play_cb_ping: i32,
    play_cb_start_configuration: i32,
    play_cb_kick: i32,
    play_cb_transfer: i32,
    play_cb_player_chat: i32,
    play_sb_chat_ack: i32,
    play_sb_keep_alive: i32,
    play_sb_pong: i32,
    play_sb_configuration_acknowledged: i32,
    play_sb_player_loaded: i32,
    play_cb_open_window: i32,
    play_cb_respawn: i32,
    play_sb_close_window: i32,
}

macro_rules! ids {
    ($proto:ident, $game:expr, $fixture:literal) => {{
        use ghast_protocol::$proto::{configuration, play};
        Ids {
            game: $game,
            fixture: include_bytes!(concat!("../../ghast-protocol/tests/fixtures/", $fixture)),
            cfg_cb_keep_alive: configuration::clientbound::id::KEEP_ALIVE,
            cfg_cb_ping: configuration::clientbound::id::PING,
            cfg_cb_finish: configuration::clientbound::id::FINISH_CONFIGURATION,
            cfg_cb_disconnect: configuration::clientbound::id::DISCONNECT,
            cfg_sb_keep_alive: configuration::serverbound::id::KEEP_ALIVE,
            cfg_sb_finish: configuration::serverbound::id::FINISH_CONFIGURATION,
            play_cb_keep_alive: play::clientbound::id::KEEP_ALIVE,
            play_cb_ping: play::clientbound::id::PING,
            play_cb_start_configuration: play::clientbound::id::START_CONFIGURATION,
            play_cb_kick: play::clientbound::id::KICK_DISCONNECT,
            play_cb_transfer: play::clientbound::id::TRANSFER,
            play_cb_player_chat: play::clientbound::id::PLAYER_CHAT,
            play_sb_chat_ack: play::serverbound::id::MESSAGE_ACKNOWLEDGEMENT,
            play_sb_keep_alive: play::serverbound::id::KEEP_ALIVE,
            play_sb_pong: play::serverbound::id::PONG,
            play_sb_configuration_acknowledged: play::serverbound::id::CONFIGURATION_ACKNOWLEDGED,
            play_sb_player_loaded: play::serverbound::id::PLAYER_LOADED,
            play_cb_open_window: play::clientbound::id::OPEN_WINDOW,
            play_cb_respawn: play::clientbound::id::RESPAWN,
            play_sb_close_window: play::serverbound::id::CLOSE_WINDOW,
        }
    }};
}

#[path = "support/capture.rs"]
mod capture;
use capture::{Record, records};

fn long(id: i64) -> Bytes {
    let mut b = BytesMut::new();
    b.put_i64(id);
    b.freeze()
}

fn int(id: i32) -> Bytes {
    let mut b = BytesMut::new();
    b.put_i32(id);
    b.freeze()
}

fn read_long(body: &Bytes) -> i64 {
    assert_eq!(body.len(), 8, "a long body");
    i64::from_be_bytes(body[..].try_into().unwrap())
}

struct Conn {
    stream: TcpStream,
    dec: FrameDecoder,
    enc: FrameEncoder,
}

impl Conn {
    /// The next packet; `None` once the client closed.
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

    /// The next packet, skipping the ones `skip` matches.
    async fn next_besides(&mut self, skip: impl Fn(i32) -> bool) -> RawPacket {
        loop {
            let p = self.recv().await.expect("client closed");
            if !skip(p.id) {
                return p;
            }
        }
    }

    /// Queues a packet; [`Conn::flush`] writes everything queued in one write.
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

    /// Waits until the client closes, reading (and dropping) what it sends, without a time
    /// limit.
    async fn until_closed(&mut self) {
        let mut buf = [0u8; 8192];
        while matches!(self.stream.read(&mut buf).await, Ok(n) if n > 0) {}
    }
}

async fn listen() -> (TcpListener, TargetAddr) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    (l, addr)
}

/// Accepts the client and replays the capture's login (with its compression) up to the
/// client's `login_acknowledged`; the connection is then in the configuration state.
async fn login(l: &TcpListener, recs: &[Record]) -> Conn {
    let (stream, _) = l.accept().await.unwrap();
    let mut c = Conn {
        stream,
        dec: FrameDecoder::new(),
        enc: FrameEncoder::new(),
    };
    // Handshake, login start.
    c.recv().await.unwrap();
    c.recv().await.unwrap();
    for r in recs.iter().filter(|r| r.state == 2 && r.dir == 0) {
        c.send(r.raw.id, r.raw.body.clone()).await;
        if r.raw.id == 0x03 {
            // set_compression
            let t = Reader::new(&r.raw.body).read_varint().unwrap();
            c.enc.set_compression(t);
            c.dec.set_compression(t);
        }
    }
    // login_acknowledged
    assert_eq!(c.recv().await.unwrap().id, 0x03);
    c
}

/// Replays the capture's configuration without its end (and without its keep-alives and pings:
/// the tests send their own).
async fn configuration(c: &mut Conn, recs: &[Record], ids: &Ids) {
    for r in recs.iter().filter(|r| {
        r.state == 3
            && r.dir == 0
            && ![ids.cfg_cb_finish, ids.cfg_cb_keep_alive, ids.cfg_cb_ping].contains(&r.raw.id)
    }) {
        c.queue(r.raw.id, r.raw.body.clone());
    }
    c.flush().await;
}

/// Ends the configuration and replays the capture's play state until the client is in the
/// world (its `player_loaded`).
async fn play(c: &mut Conn, recs: &[Record], ids: &Ids) {
    c.send(ids.cfg_cb_finish, Bytes::new()).await;
    let sb_finish = ids.cfg_sb_finish;
    c.next_besides(|id| id != sb_finish).await;
    let skip = [
        ids.play_cb_kick,
        ids.play_cb_start_configuration,
        ids.play_cb_transfer,
        ids.play_cb_keep_alive,
        ids.play_cb_ping,
    ];
    for r in recs
        .iter()
        .filter(|r| r.state == 4 && r.dir == 0 && !skip.contains(&r.raw.id))
    {
        c.queue(r.raw.id, r.raw.body.clone());
    }
    c.flush().await;
    let loaded = ids.play_sb_player_loaded;
    c.next_besides(|id| id != loaded).await;
}

fn client(addr: TargetAddr, ids: &Ids) -> Client {
    Client::new(addr, ids.game, Account::offline("KeepAlive").unwrap())
        .read_timeout(Duration::from_secs(10))
        .login_timeout(Duration::from_secs(10))
}

/// Play: several keep-alives in one read are echoed in order, each once, with the sent ids;
/// a keep-alive that arrives together with `start_configuration` is answered before
/// `configuration_acknowledged`; both configuration phases echo keep-alives.
async fn keep_alive_and_reconfiguration(ids: Ids) {
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        // A keep-alive in the first configuration phase.
        c.send(ids.cfg_cb_keep_alive, long(-42)).await;
        let cfg_ka = ids.cfg_sb_keep_alive;
        let p = c.next_besides(|id| id != cfg_ka).await;
        assert_eq!(read_long(&p.body), -42);
        play(&mut c, &recs, &ids).await;

        // Three keep-alives in one write, then a ping as the end marker.
        let sent = [0x0102_0304_0506_0708_i64, -1, i64::MIN];
        for id in sent {
            c.queue(ids.play_cb_keep_alive, long(id));
        }
        c.flush().await;
        c.send(ids.play_cb_ping, int(77)).await;
        let mut echoed = Vec::new();
        loop {
            let p = c.recv().await.expect("client closed");
            if p.id == ids.play_sb_keep_alive {
                echoed.push(read_long(&p.body));
            } else if p.id == ids.play_sb_pong {
                assert_eq!(&p.body[..], &77i32.to_be_bytes());
                break;
            }
        }
        assert_eq!(echoed, sent);

        // A ping and a keep-alive in one write: the keep-alive is answered first (vanilla
        // answers it on the network thread, the ping on the game thread's next frame).
        c.queue(ids.play_cb_ping, int(78));
        c.queue(ids.play_cb_keep_alive, long(9));
        c.flush().await;
        let (ka, pong) = (ids.play_sb_keep_alive, ids.play_sb_pong);
        let p = c.next_besides(|id| id != ka && id != pong).await;
        assert_eq!((p.id, read_long(&p.body)), (ka, 9));
        let p = c.next_besides(|id| id != ka && id != pong).await;
        assert_eq!((p.id, &p.body[..]), (pong, &78i32.to_be_bytes()[..]));

        // 65 signed messages (the acknowledgement is due with the 65th), a ping and a keep-alive in
        // one write: the keep-alive first, then the game thread's answers in their order.
        for n in 0..65u8 {
            let mut b = BytesMut::new();
            b.put_u8(n); // global index
            b.put_u128(9); // sender
            b.put_u8(n); // index
            b.put_u8(1);
            b.put_bytes(n, 256);
            b.put_slice(b"\x02hi");
            b.put_i64(0); // time
            b.put_i64(0); // salt
            b.put_u8(0); // no earlier messages
            b.put_u8(0); // no unsigned content
            b.put_u8(0); // not filtered
            b.put_u8(1); // the first chat type
            b.put_slice(b"\x08\x00\x03Ann");
            b.put_u8(0); // no target
            c.queue(ids.play_cb_player_chat, b.freeze());
        }
        c.queue(ids.play_cb_ping, int(79));
        c.queue(ids.play_cb_keep_alive, long(10));
        c.flush().await;
        let mut answers = Vec::new();
        while answers.len() < 3 {
            let wanted = [ka, pong, ids.play_sb_chat_ack];
            answers.push(c.next_besides(|id| !wanted.contains(&id)).await);
        }
        let order: Vec<i32> = answers.iter().map(|p| p.id).collect();
        assert_eq!(order, [ka, ids.play_sb_chat_ack, pong]);
        assert_eq!(answers[1].body[..], [65]);

        // Re-entry: the keep-alive read together with start_configuration goes out first.
        c.queue(ids.play_cb_keep_alive, long(7));
        c.queue(ids.play_cb_start_configuration, Bytes::new());
        c.flush().await;
        let (ka, ack) = (
            ids.play_sb_keep_alive,
            ids.play_sb_configuration_acknowledged,
        );
        let p = c.next_besides(|id| id != ka && id != ack).await;
        assert_eq!(p.id, ka, "keep-alive before configuration_acknowledged");
        assert_eq!(read_long(&p.body), 7);
        let p = c.next_besides(|id| id != ka && id != ack).await;
        assert_eq!(p.id, ack);

        // The re-entered configuration state echoes keep-alives too.
        c.send(ids.cfg_cb_keep_alive, long(11)).await;
        let p = c.next_besides(|id| id != cfg_ka).await;
        assert_eq!(read_long(&p.body), 11);

        // Back into play.
        configuration(&mut c, &recs, &ids).await;
        play(&mut c, &recs, &ids).await;
        c.send(ids.play_cb_keep_alive, long(8)).await;
        let p = c.next_besides(|id| id != ka).await;
        assert_eq!(read_long(&p.body), 8);
        drop(c);
    };
    let cl = client(addr, &ids);
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert_eq!(end.unwrap(), SessionEnd::ServerClosed);
}

/// `handleRespawn` closes the container that is open: its packet is the client's answer to the
/// respawn, once.
async fn respawn_with_an_open_container(ids: Ids) {
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        play(&mut c, &recs, &ids).await;
        let respawn = recs
            .iter()
            .find(|r| r.state == 4 && r.dir == 0 && r.raw.id == ids.play_cb_respawn)
            .map_or_else(|| respawn(ids.game.protocol()), |r| r.raw.body.clone());
        // a chest: window 9, `generic_9x3`, the title "M"
        c.queue(
            ids.play_cb_open_window,
            Bytes::from_static(b"\x09\x02\x08\x00\x01M"),
        );
        c.queue(ids.play_cb_ping, int(1));
        c.queue(ids.play_cb_respawn, respawn.clone());
        c.queue(ids.play_cb_ping, int(2));
        c.queue(ids.play_cb_respawn, respawn);
        c.queue(ids.play_cb_ping, int(3));
        c.flush().await;
        let (pong, close) = (ids.play_sb_pong, ids.play_sb_close_window);
        let mut seen = Vec::new();
        while seen.len() < 4 {
            let p = c.next_besides(|id| id != pong && id != close).await;
            seen.push((p.id, p.body[..].to_vec()));
        }
        let ping = |n: i32| (pong, n.to_be_bytes().to_vec());
        assert_eq!(seen, [ping(1), (close, vec![9]), ping(2), ping(3)]);
        drop(c);
    };
    let cl = client(addr, &ids);
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert_eq!(end.unwrap(), SessionEnd::ServerClosed);
}

/// A respawn in the overworld (nothing kept).
fn respawn(protocol: i32) -> Bytes {
    let mut b = BytesMut::new();
    b.put_slice(b"\x00\x13minecraft:overworld");
    // 26.4 dropped the hashed seed and the debug flag, 26.3 made the game modes VarInts.
    if protocol < 778 {
        b.put_i64(0);
    }
    if protocol < 777 {
        b.put_slice(&[0, 0xff]);
    } else {
        b.put_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0x0f]);
    }
    if protocol < 778 {
        b.put_u8(0);
    }
    b.put_slice(&[0, 0, 0, 63, 0]);
    b.freeze()
}

/// A server (a proxy, a queue) holds the client in the first configuration phase for 40 s,
/// with a keep-alive every 5 s: vanilla stays (its read timeout is 30 s between packets), so
/// the client must too, although its login budget is shorter; then it goes on into play.
async fn configuration_held_with_keep_alives(ids: Ids) {
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        let cfg_ka = ids.cfg_sb_keep_alive;
        for i in 0..8 {
            tokio::time::sleep(Duration::from_secs(5)).await;
            c.send(ids.cfg_cb_keep_alive, long(1000 + i)).await;
            let p = c.next_besides(|id| id != cfg_ka).await;
            assert_eq!(read_long(&p.body), 1000 + i);
        }
        play(&mut c, &recs, &ids).await;
        drop(c);
    };
    let cl = client(addr, &ids)
        .read_timeout(Duration::from_secs(30))
        .login_timeout(Duration::from_secs(10));
    let mut idle = Idle;
    let started = tokio::time::Instant::now();
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert_eq!(end.unwrap(), SessionEnd::ServerClosed);
    assert!(started.elapsed() >= Duration::from_secs(40));
}

/// A silent server in the configuration state: `Timeout` once nothing arrived for the read
/// timeout (not after the shorter login budget).
async fn silent_configuration_times_out(ids: Ids) {
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        c.until_closed().await;
    };
    let cl = client(addr, &ids)
        .read_timeout(Duration::from_secs(30))
        .login_timeout(Duration::from_secs(10));
    let mut idle = Idle;
    let started = tokio::time::Instant::now();
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Err(ClientError::Timeout(_))), "{end:?}");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_secs(30) && waited < Duration::from_secs(31),
        "{waited:?}"
    );
}

/// A server that goes silent after asking for a reconfiguration: `Timeout` after the read
/// timeout, no hang.
async fn silent_reconfiguration_times_out(ids: Ids) {
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let (acked_tx, acked_rx) = tokio::sync::oneshot::channel();
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        play(&mut c, &recs, &ids).await;
        c.send(ids.play_cb_start_configuration, Bytes::new()).await;
        let ack = ids.play_sb_configuration_acknowledged;
        c.next_besides(|id| id != ack).await;
        acked_tx.send(tokio::time::Instant::now()).unwrap();
        c.until_closed().await;
    };
    let cl = client(addr, &ids)
        .read_timeout(Duration::from_secs(30))
        .login_timeout(Duration::from_secs(10));
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Err(ClientError::Timeout(_))), "{end:?}");
    let waited = acked_rx.await.unwrap().elapsed();
    assert!(
        waited >= Duration::from_secs(29) && waited < Duration::from_secs(31),
        "{waited:?}"
    );
}

/// A shutdown while the client waits in a re-entered configuration state ends the session.
async fn shutdown_during_reconfiguration(ids: Ids) {
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        play(&mut c, &recs, &ids).await;
        c.send(ids.play_cb_start_configuration, Bytes::new()).await;
        let ack = ids.play_sb_configuration_acknowledged;
        c.next_besides(|id| id != ack).await;
        stop_tx.send(()).unwrap();
        c.until_closed().await;
    };
    let cl = client(addr, &ids);
    let mut idle = Idle;
    let shutdown = async {
        let _ = stop_rx.await;
    };
    let (end, ()) = tokio::join!(cl.run_until(&mut idle, shutdown), server);
    assert_eq!(end.unwrap(), SessionEnd::Shutdown);
}

/// `Duration::MAX` as the read timeout means none, in the configuration state too.
async fn no_read_timeout(ids: Ids) {
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        play(&mut c, &recs, &ids).await;
    };
    let cl = client(addr, &ids).read_timeout(Duration::MAX);
    let mut idle = Idle;
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert_eq!(end.unwrap(), SessionEnd::ServerClosed);
}

/// A kick, or a close without a reason, while a running session is back in the configuration
/// state (a proxy whose target server refuses the player) ends the session as in play: it is
/// not a refused login. The same kick before the first play state still is one.
async fn kick_or_close_during_reconfiguration(ids: Ids) {
    // A network text component that is only a string: NBT tag 8 (no name), length, bytes.
    const REASON: &str = "\u{a7}cfull \"today\"";
    let reason = {
        let mut b = BytesMut::new();
        b.put_u8(8);
        b.put_u16(u16::try_from(REASON.len()).unwrap());
        b.put_slice(REASON.as_bytes());
        b.freeze()
    };
    for kick in [true, false] {
        let recs = records(ids.fixture);
        let (l, addr) = listen().await;
        let server = async {
            let mut c = login(&l, &recs).await;
            configuration(&mut c, &recs, &ids).await;
            play(&mut c, &recs, &ids).await;
            c.send(ids.play_cb_start_configuration, Bytes::new()).await;
            let ack = ids.play_sb_configuration_acknowledged;
            c.next_besides(|id| id != ack).await;
            if kick {
                c.send(ids.cfg_cb_disconnect, reason.clone()).await;
            }
        };
        let mut idle = Idle;
        let cl = client(addr, &ids);
        let (end, ()) = tokio::join!(cl.run(&mut idle), server);
        let want = if kick {
            SessionEnd::Kicked {
                reason: "full \"today\"".to_owned(),
                json: "\"\u{a7}cfull \\\"today\\\"\"".to_owned(),
            }
        } else {
            SessionEnd::ServerClosed
        };
        assert_eq!(end.unwrap(), want);
    }

    // A component with a key and a colour, in play: the session end has all of it.
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        play(&mut c, &recs, &ids).await;
        let mut b = BytesMut::new();
        b.put_u8(10);
        for (key, value) in [
            ("translate", "multiplayer.disconnect.idling"),
            ("color", "red"),
        ] {
            b.put_u8(8);
            for s in [key, value] {
                b.put_u16(u16::try_from(s.len()).unwrap());
                b.put_slice(s.as_bytes());
            }
        }
        b.put_u8(0);
        c.send(ids.play_cb_kick, b.freeze()).await;
        c.until_closed().await;
    };
    let mut idle = Idle;
    let cl = client(addr, &ids);
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    let Ok(SessionEnd::Kicked { json, .. }) = end else {
        panic!("{end:?}");
    };
    assert_eq!(
        json,
        r#"{"translate":"multiplayer.disconnect.idling","color":"red"}"#
    );

    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        c.send(ids.cfg_cb_disconnect, reason.clone()).await;
        c.until_closed().await;
    };
    let mut idle = Idle;
    let cl = client(addr, &ids);
    let (end, ()) = tokio::join!(cl.run(&mut idle), server);
    assert!(matches!(end, Err(ClientError::LoginRefused(_))), "{end:?}");
}

/// `follow_transfers` gives up after 8 transfers in a row, not after 8 in the whole run: a
/// session that was played for a while starts the count again, one that is sent on at once does
/// not.
async fn transfers_in_a_row(ids: Ids) {
    let recs = records(ids.fixture);
    for (stay, transfers, end_after) in [
        (Duration::from_secs(60), 10, SessionEnd::ServerClosed),
        (
            Duration::ZERO,
            9,
            SessionEnd::Transferred {
                host: "127.0.0.1".to_owned(),
                port: 0,
            },
        ),
    ] {
        let (l, addr) = listen().await;
        let port = l.local_addr().unwrap().port();
        let mut body = BytesMut::new();
        body.put_u8(9);
        body.put_slice(b"127.0.0.1");
        // The port, a VarInt of three bytes (ephemeral ports are above 16383).
        assert!(port > 0x3FFF);
        body.put_slice(&[
            port as u8 | 0x80,
            (port >> 7) as u8 | 0x80,
            (port >> 14) as u8,
        ]);
        let body = body.freeze();
        let server = async {
            for _ in 0..transfers {
                let mut c = login(&l, &recs).await;
                configuration(&mut c, &recs, &ids).await;
                play(&mut c, &recs, &ids).await;
                tokio::time::sleep(stay).await;
                c.send(ids.play_cb_transfer, body.clone()).await;
                c.until_closed().await;
            }
            if !stay.is_zero() {
                let mut c = login(&l, &recs).await;
                configuration(&mut c, &recs, &ids).await;
                play(&mut c, &recs, &ids).await;
            }
        };
        let cl = client(addr, &ids)
            .read_timeout(Duration::MAX)
            .follow_transfers(true);
        let mut idle = Idle;
        // The server stops with the client: one that gives up early leaves it waiting.
        let end = tokio::select! {
            end = cl.run(&mut idle) => end.unwrap(),
            () = async { server.await; std::future::pending().await } => unreachable!(),
        };
        let end = match end {
            SessionEnd::Transferred { host, port: p } => {
                assert_eq!(p, port);
                SessionEnd::Transferred { host, port: 0 }
            }
            end => end,
        };
        assert_eq!(end, end_after, "{stay:?}");
    }
}

macro_rules! version {
    ($name:ident, $feature:literal, $proto:ident, $game:expr, $fixture:literal) => {
        #[cfg(feature = $feature)]
        mod $name {
            use super::*;

            #[tokio::test(start_paused = true)]
            async fn transfers_in_a_row() {
                super::transfers_in_a_row(ids()).await;
            }

            fn ids() -> Ids {
                ids!($proto, $game, $fixture)
            }

            #[tokio::test]
            async fn keep_alive_and_reconfiguration() {
                super::keep_alive_and_reconfiguration(ids()).await;
            }

            #[tokio::test]
            async fn respawn_with_an_open_container() {
                super::respawn_with_an_open_container(ids()).await;
            }

            #[tokio::test(start_paused = true)]
            async fn configuration_held_with_keep_alives() {
                super::configuration_held_with_keep_alives(ids()).await;
            }

            #[tokio::test(start_paused = true)]
            async fn silent_configuration_times_out() {
                super::silent_configuration_times_out(ids()).await;
            }

            #[tokio::test(start_paused = true)]
            async fn silent_reconfiguration_times_out() {
                super::silent_reconfiguration_times_out(ids()).await;
            }

            #[tokio::test]
            async fn shutdown_during_reconfiguration() {
                super::shutdown_during_reconfiguration(ids()).await;
            }

            #[tokio::test]
            async fn no_read_timeout() {
                super::no_read_timeout(ids()).await;
            }

            #[tokio::test]
            async fn kick_or_close_during_reconfiguration() {
                super::kick_or_close_during_reconfiguration(ids()).await;
            }
        }
    };
}

version!(
    v26_1,
    "v26_1",
    v26_1,
    GameVersion::V26_1,
    "capture_26_1_2.bin.zz"
);
version!(
    v26_2,
    "v26_2",
    v26_2,
    GameVersion::V26_2,
    "capture_26_2.bin.zz"
);
version!(
    v26_3,
    "v26_3",
    v26_3,
    GameVersion::V26_3,
    "capture_26_3.bin.zz"
);
