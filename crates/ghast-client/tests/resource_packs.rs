//! Server resource packs on 26.x through the whole client, against a fake server that replays a
//! real vanilla session (the captures of `ghast-protocol/tests/fixtures`) and offers packs in
//! the configuration state and in play: the statuses byte-exact and when they go out (the
//! paused clock makes the delays exact), keep-alives answered while a pack "loads", removals,
//! a pack still loading when the configuration ends, the events the behaviour sees and, with the
//! `resource-pack-download` feature, the real download (headers, SHA-1, a SOCKS5 proxy with
//! remote DNS, a policy that forbids going direct).

#![cfg(any(feature = "v26_1", feature = "v26_3"))]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{BufMut, Bytes, BytesMut};
use ghast_client::connect::TargetAddr;
use ghast_client::packs::{PackTiming, ResourcePackEvent, ResourcePackPolicy};
use ghast_client::{Account, Behavior, Client, GameVersion, SessionEnd, TickContext};
use ghast_protocol::codec::Reader;
use ghast_protocol::{FrameDecoder, FrameEncoder, RawPacket};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;

#[path = "support/capture.rs"]
mod capture;
use capture::{Record, records};

/// The packet ids a test needs, per version.
#[derive(Clone, Copy)]
struct Ids {
    game: GameVersion,
    fixture: &'static [u8],
    cfg_cb_keep_alive: i32,
    cfg_cb_ping: i32,
    cfg_cb_finish: i32,
    cfg_cb_add_pack: i32,
    cfg_cb_remove_pack: i32,
    cfg_sb_keep_alive: i32,
    cfg_sb_finish: i32,
    cfg_sb_pack: i32,
    play_cb_keep_alive: i32,
    play_cb_ping: i32,
    play_cb_start_configuration: i32,
    play_cb_kick: i32,
    play_cb_transfer: i32,
    play_cb_add_pack: i32,
    play_cb_remove_pack: i32,
    play_sb_pack: i32,
    play_sb_player_loaded: i32,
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
            cfg_cb_add_pack: configuration::clientbound::id::ADD_RESOURCE_PACK,
            cfg_cb_remove_pack: configuration::clientbound::id::REMOVE_RESOURCE_PACK,
            cfg_sb_keep_alive: configuration::serverbound::id::KEEP_ALIVE,
            cfg_sb_finish: configuration::serverbound::id::FINISH_CONFIGURATION,
            cfg_sb_pack: configuration::serverbound::id::RESOURCE_PACK_RECEIVE,
            play_cb_keep_alive: play::clientbound::id::KEEP_ALIVE,
            play_cb_ping: play::clientbound::id::PING,
            play_cb_start_configuration: play::clientbound::id::START_CONFIGURATION,
            play_cb_kick: play::clientbound::id::KICK_DISCONNECT,
            play_cb_transfer: play::clientbound::id::TRANSFER,
            play_cb_add_pack: play::clientbound::id::ADD_RESOURCE_PACK,
            play_cb_remove_pack: play::clientbound::id::REMOVE_RESOURCE_PACK,
            play_sb_pack: play::serverbound::id::RESOURCE_PACK_RECEIVE,
            play_sb_player_loaded: play::serverbound::id::PLAYER_LOADED,
        }
    }};
}

fn long(id: i64) -> Bytes {
    let mut b = BytesMut::new();
    b.put_i64(id);
    b.freeze()
}

fn string(b: &mut BytesMut, s: &str) {
    b.put_u8(u8::try_from(s.len()).unwrap());
    b.put_slice(s.as_bytes());
}

/// `add_resource_pack`: uuid, url, hash, required, optional prompt (an NBT string tag).
fn push(id: u128, url: &str, hash: &str, required: bool, prompt: Option<&str>) -> Bytes {
    let mut b = BytesMut::new();
    b.put_u128(id);
    string(&mut b, url);
    string(&mut b, hash);
    b.put_u8(u8::from(required));
    match prompt {
        Some(p) => {
            b.put_u8(1);
            b.put_u8(8);
            b.put_u16(u16::try_from(p.len()).unwrap());
            b.put_slice(p.as_bytes());
        }
        None => b.put_u8(0),
    }
    b.freeze()
}

/// `remove_resource_pack`: an optional uuid.
fn pop(id: Option<u128>) -> Bytes {
    let mut b = BytesMut::new();
    match id {
        Some(id) => {
            b.put_u8(1);
            b.put_u128(id);
        }
        None => b.put_u8(0),
    }
    b.freeze()
}

/// A `resource_pack_receive`: (pack id, status).
fn status(p: &RawPacket) -> (u128, i32) {
    assert!(p.body.len() >= 17, "{:?}", p.body);
    let id = u128::from_be_bytes(p.body[..16].try_into().unwrap());
    let rest = p.body.slice(16..);
    let mut r = Reader::new(&rest);
    let s = r.read_varint().unwrap();
    assert_eq!(r.remaining(), 0, "nothing after the status");
    (id, s)
}

thread_local! {
    /// The test runs on a paused clock ([`Conn::read_paced`]).
    static PAUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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
            let mut buf = [0u8; 8192];
            let n = if PAUSED.get() {
                self.read_paced(&mut buf).await
            } else {
                tokio::time::timeout(Duration::from_secs(5), self.stream.read(&mut buf))
                    .await
                    .expect("client went quiet")
            }
            .ok()?;
            if n == 0 {
                return None;
            }
            self.dec.push(&buf[..n]);
        }
    }

    /// A read on a paused clock. An idle runtime moves that clock to the next timer, also while
    /// bytes are still on their way through the socket (seen on a busy machine: straight to the
    /// limit). So the runtime does not idle here: the clock moves by hand, one client tick after
    /// the client had 100 turns (20 ms at least) and sent nothing. Turns, not time: a starved
    /// process may get none for a while.
    async fn read_paced(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        for _ in 0..100 {
            for _ in 0..100 {
                match self.stream.try_read(buf) {
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    r => return r,
                }
                std::thread::sleep(Duration::from_micros(200));
                tokio::task::yield_now().await;
            }
            tokio::time::advance(Duration::from_millis(50)).await;
        }
        panic!("client went quiet");
    }

    /// The next packet `want` matches (others are dropped).
    async fn next_of(&mut self, want: impl Fn(i32) -> bool) -> RawPacket {
        loop {
            let p = self.recv().await.expect("client closed");
            if want(p.id) {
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

/// The capture's login, up to the client's `login_acknowledged`.
async fn login(l: &TcpListener, recs: &[Record]) -> Conn {
    let (stream, _) = l.accept().await.unwrap();
    let mut c = Conn {
        stream,
        dec: FrameDecoder::new(),
        enc: FrameEncoder::new(),
    };
    c.recv().await.unwrap();
    c.recv().await.unwrap();
    for r in recs.iter().filter(|r| r.state == 2 && r.dir == 0) {
        c.send(r.raw.id, r.raw.body.clone()).await;
        if r.raw.id == 0x03 {
            let t = Reader::new(&r.raw.body).read_varint().unwrap();
            c.enc.set_compression(t);
            c.dec.set_compression(t);
        }
    }
    assert_eq!(c.recv().await.unwrap().id, 0x03);
    c
}

/// The capture's configuration without its end, keep-alives and pings.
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

/// Ends the configuration and replays the capture's play state until `player_loaded`; returns
/// the pack statuses the client sent on the way (play state ids).
async fn play(c: &mut Conn, recs: &[Record], ids: &Ids) -> Vec<(u128, i32)> {
    c.send(ids.cfg_cb_finish, Bytes::new()).await;
    let sb_finish = ids.cfg_sb_finish;
    c.next_of(|id| id == sb_finish).await;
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
    let mut packs = Vec::new();
    loop {
        let p = c.recv().await.expect("client closed");
        if p.id == ids.play_sb_pack {
            packs.push(status(&p));
        } else if p.id == ids.play_sb_player_loaded {
            return packs;
        }
    }
}

/// Collects the behaviour's resource pack events.
#[derive(Default, Clone)]
struct Packs(Arc<Mutex<Vec<ResourcePackEvent>>>);

impl Behavior for Packs {
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let ev = ctx.events().resource_packs();
        self.0.lock().unwrap().extend(ev.iter().cloned());
    }
}

fn client(addr: TargetAddr, ids: &Ids) -> Client {
    Client::new(addr, ids.game, Account::offline("Packs").unwrap())
        .read_timeout(Duration::from_secs(10))
        .login_timeout(Duration::from_secs(10))
}

const URL: &str = "https://example.invalid/pack.zip";

/// The configuration state and play with delays: every status at its tick, keep-alives
/// answered while a pack waits, removals, a pack carried from the configuration into play, and
/// the behaviour's events.
async fn delayed_answers(ids: Ids) {
    PAUSED.set(true);
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        let (pack, ka) = (ids.cfg_sb_pack, ids.cfg_sb_keep_alive);
        let is_pack_or_ka = |id| id == pack || id == ka;
        // A required pack, an optional one, one with a URL vanilla rejects; then a keep-alive.
        let t0 = Instant::now();
        c.queue(ids.cfg_cb_add_pack, push(1, URL, "", true, Some("Take it")));
        c.queue(ids.cfg_cb_add_pack, push(2, URL, "", false, None));
        c.queue(
            ids.cfg_cb_add_pack,
            push(3, "ftp://example.invalid/p", "", true, None),
        );
        c.queue(ids.cfg_cb_keep_alive, long(5));
        c.flush().await;
        let mut got = Vec::new();
        while got.len() < 6 {
            let p = c.next_of(is_pack_or_ka).await;
            let at = (Instant::now() - t0).as_millis();
            if p.id == ka {
                got.push((0, -5, at));
            } else {
                let (id, s) = status(&p);
                got.push((id, s, at));
            }
        }
        // Accepted / declined / invalid URL at once, the keep-alive answered while pack 1
        // "downloads" (4 ticks) and "loads" (10 ticks).
        assert_eq!(
            got,
            [
                (1, 3, 0),
                (2, 1, 0),
                (3, 5, 0),
                (0, -5, 0),
                (1, 4, 200),
                (1, 0, 700)
            ]
        );
        // Removed while it downloads: accepted, then nothing for it.
        c.queue(ids.cfg_cb_add_pack, push(4, URL, "", true, None));
        c.queue(ids.cfg_cb_remove_pack, pop(Some(4)));
        c.flush().await;
        assert_eq!(status(&c.next_of(is_pack_or_ka).await), (4, 3));
        tokio::time::sleep(Duration::from_secs(1)).await;
        c.send(ids.cfg_cb_keep_alive, long(6)).await;
        let p = c.next_of(is_pack_or_ka).await;
        assert_eq!((p.id, &p.body[..]), (ka, &long(6)[..]));
        // Still loading when the configuration ends: finished in play (play state ids).
        c.send(ids.cfg_cb_add_pack, push(5, URL, "", true, None))
            .await;
        assert_eq!(status(&c.next_of(is_pack_or_ka).await), (5, 3));
        let mut in_play = play(&mut c, &recs, &ids).await;
        while in_play.len() < 3 {
            in_play.push(status(&c.next_of(|id| id == ids.play_sb_pack).await));
        }
        // The reload that loads pack 5 keeps pack 1, and vanilla reports every pack of the
        // reload loaded (`ServerPackManager` `onSuccess`): pack 1 once more.
        assert_eq!(in_play, [(5, 4), (1, 0), (5, 0)]);
        // In play the ticks count: accepted at once, downloaded 4 ticks later; a remove-all
        // before the reload ends leaves the packs without a final answer.
        c.send(ids.play_cb_add_pack, push(6, URL, "", true, None))
            .await;
        let t1 = Instant::now();
        let p = c.next_of(|id| id == ids.play_sb_pack).await;
        assert_eq!((status(&p), (Instant::now() - t1).as_millis()), ((6, 3), 0));
        let p = c.next_of(|id| id == ids.play_sb_pack).await;
        assert_eq!(status(&p), (6, 4));
        let waited = (Instant::now() - t1).as_millis();
        assert!(
            (150..=250).contains(&waited),
            "downloaded after {waited} ms"
        );
        c.send(ids.play_cb_remove_pack, pop(None)).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        c.send(
            ids.play_cb_kick,
            Bytes::from_static(&[8, 0, 4, b'd', b'o', b'n', b'e']),
        )
        .await;
        while let Some(p) = c.recv().await {
            assert_ne!(p.id, ids.play_sb_pack, "no answer after the removal");
        }
    };
    let timing = PackTiming::new()
        .answer(0..=0)
        .download(4..=4)
        .load(10..=10);
    let cl = client(addr, &ids).resource_pack_timing(timing);
    let mut b = Packs::default();
    let events = b.0.clone();
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert!(matches!(end, Ok(SessionEnd::Kicked { .. })), "{end:?}");
    let ev = events.lock().unwrap().clone();
    // The configuration's offers reach the behaviour with the first tick, prompt text and
    // decision included.
    let offered: Vec<_> = ev
        .iter()
        .filter_map(|e| match e {
            ResourcePackEvent::Offered {
                offer,
                pack,
                decision,
            } => Some((*offer, pack.required, pack.prompt.clone(), *decision)),
            _ => None,
        })
        .collect();
    assert_eq!(offered.len(), 6, "{ev:?}");
    assert_eq!(offered[0].2.as_deref(), Some("Take it"));
    assert_eq!(offered[2].3, None, "the rejected URL asks no policy");
    assert!(ev.contains(&ResourcePackEvent::Removed(None)));
}

/// A declining client: every pack declined, in both states.
async fn decline_all(ids: Ids) {
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        c.send(ids.cfg_cb_add_pack, push(1, URL, "", true, None))
            .await;
        let pack = ids.cfg_sb_pack;
        assert_eq!(status(&c.next_of(|id| id == pack).await), (1, 1));
        play(&mut c, &recs, &ids).await;
        c.send(ids.play_cb_add_pack, push(2, URL, "", true, None))
            .await;
        let pack = ids.play_sb_pack;
        assert_eq!(status(&c.next_of(|id| id == pack).await), (2, 1));
    };
    let cl = client(addr, &ids).resource_packs(ResourcePackPolicy::DeclineAll);
    let mut b = Packs::default();
    let (end, ()) = tokio::join!(cl.run(&mut b), server);
    assert_eq!(end.unwrap(), SessionEnd::ServerClosed);
}

/// Counts the behaviour's resource pack events and the dropped ones.
#[derive(Default, Clone)]
struct PackCount(Arc<Mutex<(usize, usize)>>);

impl Behavior for PackCount {
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let ev = ctx.events();
        let mut c = self.0.lock().unwrap();
        c.0 += ev.resource_packs().len();
        c.1 += ev.resource_packs_dropped();
    }
}

/// A flood of required packs in the configuration state: the session keeps 64 packs (the
/// rest are declined at once), and the behaviour gets 64 events with the rest counted as
/// dropped.
async fn configuration_flood(ids: Ids) {
    const N: u128 = 300;
    let recs = records(ids.fixture);
    let (l, addr) = listen().await;
    let server = async {
        let mut c = login(&l, &recs).await;
        configuration(&mut c, &recs, &ids).await;
        for i in 1..=N {
            c.queue(ids.cfg_cb_add_pack, push(i, URL, "", true, None));
        }
        c.queue(ids.cfg_cb_keep_alive, long(7));
        c.flush().await;
        let (pack, ka) = (ids.cfg_sb_pack, ids.cfg_sb_keep_alive);
        let mut statuses = Vec::new();
        loop {
            let p = c.next_of(|id| id == pack || id == ka).await;
            if p.id == ka {
                break;
            }
            statuses.push(status(&p));
        }
        play(&mut c, &recs, &ids).await;
        statuses
    };
    let cl = client(addr, &ids);
    let mut b = PackCount::default();
    let count = b.0.clone();
    let (end, statuses) = tokio::join!(cl.run(&mut b), server);
    assert_eq!(end.unwrap(), SessionEnd::ServerClosed);
    let kept = statuses.iter().filter(|s| s.1 == 3).count();
    assert_eq!(kept, 64);
    for i in 65..=N {
        assert_eq!(
            statuses.iter().filter(|s| s.0 == i).collect::<Vec<_>>(),
            [&(i, 1)]
        );
    }
    let (events, dropped) = *count.lock().unwrap();
    assert_eq!(events, 64);
    // Every offer and every status is an event.
    assert_eq!(events + dropped, N as usize + statuses.len());
}

#[cfg(feature = "resource-pack-download")]
mod download {
    use super::*;
    use ghast_client::connect::{Connector, ProxyPolicy, Route, Socks5Proxy};
    use ghast_client::packs::PackDownload;
    use sha1::{Digest, Sha1};

    /// A one-shot HTTP server: answers every request with `body`; returns the request heads.
    pub(super) async fn http(body: &'static [u8]) -> (u16, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let heads = Arc::new(Mutex::new(Vec::new()));
        let h = heads.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else {
                    return;
                };
                let h = h.clone();
                tokio::spawn(async move {
                    let mut req = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        let n = s.read(&mut buf).await.unwrap();
                        if n == 0 {
                            return;
                        }
                        req.extend_from_slice(&buf[..n]);
                    }
                    h.lock()
                        .unwrap()
                        .push(String::from_utf8_lossy(&req).into_owned());
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    s.write_all(head.as_bytes()).await.unwrap();
                    s.write_all(body).await.unwrap();
                    let _ = s.shutdown().await;
                });
            }
        });
        (port, heads)
    }

    /// A SOCKS5 proxy without auth that sends every CONNECT to `to`; records the requested
    /// addresses (domain names as given: remote DNS).
    pub(super) async fn socks(to: u16) -> (TargetAddr, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = TargetAddr::from(l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else {
                    return;
                };
                let seen = s2.clone();
                tokio::spawn(async move {
                    let mut g = [0u8; 2];
                    s.read_exact(&mut g).await.unwrap();
                    let mut m = vec![0u8; usize::from(g[1])];
                    s.read_exact(&mut m).await.unwrap();
                    s.write_all(&[5, 0]).await.unwrap();
                    let mut h = [0u8; 4];
                    s.read_exact(&mut h).await.unwrap();
                    let target = match h[3] {
                        3 => {
                            let n = s.read_u8().await.unwrap();
                            let mut d = vec![0u8; usize::from(n)];
                            s.read_exact(&mut d).await.unwrap();
                            String::from_utf8(d).unwrap()
                        }
                        1 => {
                            let mut a = [0u8; 4];
                            s.read_exact(&mut a).await.unwrap();
                            std::net::Ipv4Addr::from(a).to_string()
                        }
                        t => panic!("address type {t}"),
                    };
                    let port = s.read_u16().await.unwrap();
                    seen.lock().unwrap().push(format!("{target}:{port}"));
                    s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                    let mut up = TcpStream::connect(("127.0.0.1", to)).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
                });
            }
        });
        (addr, seen)
    }

    pub(super) fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    pub(super) const BODY: &[u8] = b"PK\x05\x06 a pack, as far as a hash can tell";

    /// Direct download on the local host: the vanilla headers, "downloaded" only after the
    /// body, a hash mismatch fails that pack; then through a SOCKS5 proxy with remote DNS, and
    /// a host the policy wants proxied with no proxy set fails instead of going direct.
    pub(super) async fn real_download(ids: Ids) {
        let (port, heads) = http(BODY).await;
        let (proxy, seen) = socks(port).await;
        let good = hex(&Sha1::digest(BODY));
        let recs = records(ids.fixture);
        let (l, addr) = listen().await;
        let local = format!("http://127.0.0.1:{port}/pack.zip");
        let remote = format!("http://packs.test:{port}/pack.zip");
        let server = async {
            let mut c = login(&l, &recs).await;
            configuration(&mut c, &recs, &ids).await;
            let pack = ids.cfg_sb_pack;
            c.send(ids.cfg_cb_add_pack, push(1, &local, &good, true, None))
                .await;
            let mut got = Vec::new();
            while got.len() < 3 {
                got.push(status(&c.next_of(|id| id == pack).await));
            }
            assert_eq!(got, [(1, 3), (1, 4), (1, 0)]);
            c.send(
                ids.cfg_cb_add_pack,
                push(2, &local, &"0".repeat(40), true, None),
            )
            .await;
            let mut got = Vec::new();
            while got.len() < 2 {
                got.push(status(&c.next_of(|id| id == pack).await));
            }
            assert_eq!(got, [(2, 3), (2, 2)], "hash mismatch: failed download");
            c.send(ids.cfg_cb_add_pack, push(3, &remote, &good, true, None))
                .await;
            let mut got = Vec::new();
            while got.len() < 4 {
                got.push(status(&c.next_of(|id| id == pack).await));
            }
            // The reload keeps pack 1 and reports it loaded again (vanilla).
            assert_eq!(got, [(3, 3), (3, 4), (1, 0), (3, 0)], "through the proxy");
            play(&mut c, &recs, &ids).await;
        };
        // The game server is local (direct); the pack host only through the proxy.
        let policy = ProxyPolicy::custom(|t| {
            if t.is_local() {
                Route::Direct
            } else {
                Route::Proxy
            }
        });
        let cl = client(addr.clone(), &ids)
            .connector(
                Connector::new()
                    .with_proxy(Socks5Proxy::new(proxy))
                    .with_policy(policy.clone()),
            )
            // The first pack host is this machine.
            .download_resource_packs(Some(PackDownload::new().allow_local(true)));
        let mut b = Packs::default();
        let events = b.0.clone();
        let (end, ()) = tokio::join!(cl.run(&mut b), server);
        assert_eq!(end.unwrap(), SessionEnd::ServerClosed);
        let requests = heads.clone();
        let heads = requests.lock().unwrap().clone();
        assert_eq!(heads.len(), 3, "{heads:?}");
        let uuid = Account::offline("Packs")
            .unwrap()
            .uuid()
            .simple()
            .to_string();
        let v = ids.game.name();
        let format = match ids.game {
            GameVersion::V26_1 => "84.0",
            _ => "97.1",
        };
        for want in [
            "GET /pack.zip HTTP/1.1\r\n".to_owned(),
            "X-Minecraft-Username: Packs\r\n".to_owned(),
            format!("X-Minecraft-UUID: {uuid}\r\n"),
            format!("X-Minecraft-Version: {v}\r\n"),
            format!("X-Minecraft-Version-ID: {v}\r\n"),
            format!("X-Minecraft-Pack-Format: {format}\r\n"),
            format!("User-Agent: Minecraft Java/{v}\r\n"),
        ] {
            // Header names are case-insensitive (the client writes them title-cased:
            // `X-Minecraft-Uuid`); the values exactly as vanilla's.
            let (name, value) = want.split_once(": ").unwrap_or((&want, ""));
            let found = heads[0].lines().any(|l| {
                let (n, v) = l.split_once(": ").unwrap_or((l, ""));
                n.eq_ignore_ascii_case(name) && format!("{v}\r\n") == value
            }) || heads[0].contains(&want);
            assert!(found, "{want:?} in {}", heads[0]);
        }
        assert!(
            heads[2].contains(&format!("Host: packs.test:{port}\r\n")),
            "{}",
            heads[2]
        );
        assert_eq!(*seen.lock().unwrap(), [format!("packs.test:{port}")]);
        let ev = events.lock().unwrap().clone();
        let fetched = ev
            .iter()
            .filter(|e| matches!(e, ResourcePackEvent::Fetched { size, .. } if *size == BODY.len() as u64))
            .count();
        assert_eq!(fetched, 2, "{ev:?}");
        assert!(
            ev.iter()
                .any(|e| matches!(e, ResourcePackEvent::FetchFailed { offer: 1, reason } if reason.contains("hash")))
        );

        // A host the policy routes through a proxy, and none is set: never direct.
        let (l, addr) = listen().await;
        let server = async {
            let mut c = login(&l, &recs).await;
            configuration(&mut c, &recs, &ids).await;
            c.send(ids.cfg_cb_add_pack, push(1, &remote, &good, true, None))
                .await;
            let pack = ids.cfg_sb_pack;
            let mut got = Vec::new();
            while got.len() < 2 {
                got.push(status(&c.next_of(|id| id == pack).await));
            }
            assert_eq!(got, [(1, 3), (1, 2)]);
            play(&mut c, &recs, &ids).await;
        };
        let cl = client(addr, &ids)
            .connector(Connector::new().with_policy(policy))
            .download_resource_packs(Some(PackDownload::new()));
        let mut b = Packs::default();
        let (end, ()) = tokio::join!(cl.run(&mut b), server);
        assert_eq!(end.unwrap(), SessionEnd::ServerClosed);
        assert_eq!(requests.lock().unwrap().len(), 3, "no new request went out");
        assert_eq!(seen.lock().unwrap().len(), 1, "nor through a proxy");
    }

    /// An HTTP server that reads a request and never answers; `closed` fires when the client
    /// drops the connection.
    pub(super) async fn hang() -> (u16, Arc<tokio::sync::Notify>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let closed = Arc::new(tokio::sync::Notify::new());
        let c = closed.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let c = c.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    while s.read(&mut buf).await.is_ok_and(|n| n > 0) {}
                    c.notify_one();
                });
            }
        });
        (port, closed)
    }

    /// A pack the server removes while its real download hangs: the download stops (its
    /// connection closes) and the next pack downloads and loads at once instead of waiting
    /// for the hung one's time-out. By default a local pack host is refused.
    pub(super) async fn removed_pack_stops_its_download(ids: Ids) {
        let (slow, closed) = hang().await;
        let (port, _) = http(BODY).await;
        let recs = records(ids.fixture);
        let (l, addr) = listen().await;
        let server = async {
            let mut c = login(&l, &recs).await;
            configuration(&mut c, &recs, &ids).await;
            let pack = ids.cfg_sb_pack;
            let closed = closed.notified();
            c.send(
                ids.cfg_cb_add_pack,
                push(1, &format!("http://127.0.0.1:{slow}/p"), "", true, None),
            )
            .await;
            assert_eq!(status(&c.next_of(|id| id == pack).await), (1, 3));
            tokio::time::sleep(Duration::from_millis(200)).await;
            c.send(ids.cfg_cb_remove_pack, pop(Some(1))).await;
            tokio::time::timeout(Duration::from_secs(5), closed)
                .await
                .expect("the removed pack's download stops");
            c.send(
                ids.cfg_cb_add_pack,
                push(2, &format!("http://127.0.0.1:{port}/p"), "", true, None),
            )
            .await;
            let mut got = Vec::new();
            while got.len() < 3 {
                got.push(status(&c.next_of(|id| id == pack).await));
            }
            assert_eq!(got, [(2, 3), (2, 4), (2, 0)]);
            play(&mut c, &recs, &ids).await;
        };
        // The pack's time-out is far longer than the server's patience above.
        let download = PackDownload::new()
            .allow_local(true)
            .timeout(Duration::from_secs(120));
        let cl = client(addr, &ids).download_resource_packs(Some(download));
        let mut b = Packs::default();
        let (end, ()) = tokio::join!(cl.run(&mut b), server);
        assert_eq!(end.unwrap(), SessionEnd::ServerClosed);

        // Default: a local pack host fails the download without a request.
        let (port, heads) = http(BODY).await;
        let (l, addr) = listen().await;
        let server = async {
            let mut c = login(&l, &recs).await;
            configuration(&mut c, &recs, &ids).await;
            c.send(
                ids.cfg_cb_add_pack,
                push(3, &format!("http://127.0.0.1:{port}/p"), "", true, None),
            )
            .await;
            let pack = ids.cfg_sb_pack;
            let mut got = Vec::new();
            while got.len() < 2 {
                got.push(status(&c.next_of(|id| id == pack).await));
            }
            assert_eq!(got, [(3, 3), (3, 2)]);
            play(&mut c, &recs, &ids).await;
        };
        let cl = client(addr, &ids).download_resource_packs(Some(PackDownload::new()));
        let mut b = Packs::default();
        let (end, ()) = tokio::join!(cl.run(&mut b), server);
        assert_eq!(end.unwrap(), SessionEnd::ServerClosed);
        assert!(heads.lock().unwrap().is_empty());
    }
}

macro_rules! version {
    ($name:ident, $feature:literal, $proto:ident, $game:expr, $fixture:literal) => {
        #[cfg(feature = $feature)]
        mod $name {
            use super::*;

            fn ids() -> Ids {
                ids!($proto, $game, $fixture)
            }

            #[tokio::test(start_paused = true)]
            async fn delayed_answers() {
                super::delayed_answers(ids()).await;
            }

            #[tokio::test]
            async fn decline_all() {
                super::decline_all(ids()).await;
            }

            #[tokio::test]
            async fn configuration_flood() {
                super::configuration_flood(ids()).await;
            }

            #[cfg(feature = "resource-pack-download")]
            #[tokio::test]
            async fn real_download() {
                super::download::real_download(ids()).await;
            }

            #[cfg(feature = "resource-pack-download")]
            #[tokio::test]
            async fn removed_pack_stops_its_download() {
                super::download::removed_pack_stops_its_download(ids()).await;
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
    v26_3,
    "v26_3",
    v26_3,
    GameVersion::V26_3,
    "capture_26_3.bin.zz"
);
