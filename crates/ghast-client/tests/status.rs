//! Server list ping (`ghast_client::status`) against in-process fake status servers: a vanilla
//! style one, a proxy style one, broken ones, slow ones, and the SOCKS5 / resolver paths of the
//! connector. The wire is checked byte for byte.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ghast_auth::connect::{Resolve, ResolveFuture};
use ghast_client::GameVersion;
use ghast_client::connect::{Connector, ProxyPolicy, Socks5Proxy, TargetAddr};
use ghast_client::status::{ServerStatus, StatusError, StatusOptions, status, status_with};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

// ---------------------------------------------------------------------------------------------
// Wire helpers of the fake server (independent of the library's codec).

fn varint(mut v: u32, out: &mut Vec<u8>) {
    loop {
        if v < 0x80 {
            out.push(v as u8);
            return;
        }
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
}

async fn read_varint(s: &mut TcpStream) -> io::Result<u32> {
    let mut v = 0u32;
    for i in 0..5 {
        let b = s.read_u8().await?;
        v |= u32::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err(io::Error::other("varint too long"))
}

/// Reads one uncompressed frame: the bytes after the length prefix (id + body).
async fn read_frame(s: &mut TcpStream) -> io::Result<Vec<u8>> {
    let len = read_varint(s).await? as usize;
    let mut buf = vec![0; len];
    s.read_exact(&mut buf).await?;
    Ok(buf)
}

fn frame(id: u8, body: &[u8]) -> Vec<u8> {
    let mut inner = vec![id];
    inner.extend_from_slice(body);
    let mut out = Vec::new();
    varint(inner.len() as u32, &mut out);
    out.extend_from_slice(&inner);
    out
}

fn string(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    varint(s.len() as u32, &mut out);
    out.extend_from_slice(s.as_bytes());
    out
}

/// The handshake frame body (id included) the client must send.
fn expected_handshake(protocol: u32, host: &str, port: u16) -> Vec<u8> {
    let mut out = vec![0x00];
    varint(protocol, &mut out);
    out.extend_from_slice(&string(host));
    out.extend_from_slice(&port.to_be_bytes());
    out.push(0x01);
    out
}

/// What the fake server saw.
#[derive(Debug, Default)]
struct Seen {
    handshake: Vec<u8>,
    request: Vec<u8>,
    ping: Option<Vec<u8>>,
}

#[derive(Clone)]
enum Answer {
    /// The status JSON; `{proto}` is replaced by the handshake's protocol number.
    Json(&'static str),
    /// Raw frame bytes instead of a status response.
    Raw(Vec<u8>),
    /// Close the connection without answering.
    Close,
    /// Never answer (keep the socket open).
    Hang,
}

#[derive(Clone, Copy, PartialEq)]
enum Pong {
    Echo,
    Close,
    Hang,
}

/// Serves one status exchange on an accepted socket.
async fn serve_status(mut s: TcpStream, answer: Answer, pong: Pong) -> io::Result<Seen> {
    let mut seen = Seen {
        handshake: read_frame(&mut s).await?,
        ..Seen::default()
    };
    seen.request = read_frame(&mut s).await?;
    let json = match answer {
        Answer::Json(j) => j,
        Answer::Raw(bytes) => {
            s.write_all(&bytes).await?;
            return Ok(seen);
        }
        Answer::Close => return Ok(seen),
        Answer::Hang => {
            tokio::time::sleep(Duration::from_secs(30)).await;
            return Ok(seen);
        }
    };
    // Protocol number of the handshake (after the id byte).
    let mut r = &seen.handshake[1..];
    let mut proto = 0u32;
    for i in 0..5 {
        let b = r[0];
        r = &r[1..];
        proto |= u32::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            break;
        }
    }
    let json = json.replace("{proto}", &(proto as i32).to_string());
    s.write_all(&frame(0x00, &string(&json))).await?;
    match pong {
        Pong::Close => return Ok(seen),
        Pong::Hang => {
            let ping = read_frame(&mut s).await?;
            seen.ping = Some(ping);
            tokio::time::sleep(Duration::from_secs(30)).await;
            return Ok(seen);
        }
        Pong::Echo => {}
    }
    let ping = read_frame(&mut s).await?;
    // Some latency to measure.
    tokio::time::sleep(Duration::from_millis(20)).await;
    s.write_all(&frame(0x01, &ping[1..])).await?;
    seen.ping = Some(ping);
    Ok(seen)
}

async fn fake_server(answer: Answer, pong: Pong) -> (SocketAddr, JoinHandle<io::Result<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (s, _) = listener.accept().await?;
        serve_status(s, answer, pong).await
    });
    (addr, task)
}

const VANILLA_1_8: &str = r#"{"description":{"text":"A Minecraft Server","extra":[{"text":" lobby","color":"gold"}]},"players":{"max":20,"online":2,"sample":[{"name":"Alex","id":"ec561538-f3fd-461d-aff5-086b22154bce"},{"name":"Steve","id":"8667ba71b85a4004af54457a9734eed7"}]},"version":{"name":"1.8.9","protocol":47},"favicon":"data:image/png;base64,iVBORw0KGgo="}"#;

const VANILLA_26_1: &str = r#"{"description":"§aA §lMinecraft§r Server","players":{"max":20,"online":0},"version":{"name":"26.1.2","protocol":775},"enforcesSecureChat":true}"#;

/// A multi-version proxy: answers with the pinging client's number, its own name, a sample of
/// text lines and fields the library does not know.
const PROXY: &str = r#"{"version":{"name":"Velocity 3.4.0-SNAPSHOT","protocol":{proto}},"players":{"max":"500","online":123.0,"sample":[{"name":"§6Welcome!","id":"00000000-0000-0000-0000-000000000000"},{"name":"no id"},{"id":"broken"}]},"description":[{"text":"§c§lNetwork"},{"translate":"menu.multiplayer"}],"preventsChatReports":true,"modinfo":{"type":"FML","modList":[]}}"#;

// ---------------------------------------------------------------------------------------------
// Vanilla style servers: a legacy version and a 26.x version.

#[tokio::test]
async fn vanilla_legacy_byte_exact() {
    let (addr, server) = fake_server(Answer::Json(VANILLA_1_8), Pong::Echo).await;
    let target = TargetAddr::new("localhost", addr.port()).unwrap();
    // Connect to the loopback socket, but with the host name `localhost` in the handshake.
    let connector = Connector::new().with_resolver(Arc::new(Fixed(addr, Arc::default())));
    let opts = StatusOptions::default().with_version(GameVersion::V1_8_9);
    let s = status_with(&target, &connector, &opts).await.unwrap();
    let seen = server.await.unwrap().unwrap();

    assert_eq!(
        seen.handshake,
        expected_handshake(47, "localhost", addr.port())
    );
    assert_eq!(seen.request, vec![0x00], "empty status request");
    let ping = seen.ping.expect("ping sent");
    assert_eq!(ping.len(), 9);
    assert_eq!(ping[0], 0x01);

    assert_eq!(s.version_name.as_deref(), Some("1.8.9"));
    assert_eq!(s.protocol, Some(47));
    assert_eq!(s.requested_protocol, Some(47));
    assert!(s.echoes_request());
    assert_eq!(s.game_version(), Some(GameVersion::V1_8_9));
    assert_eq!(s.description, "A Minecraft Server lobby");
    assert!(s.description_json.starts_with(r#"{"#));
    let players = s.players.as_ref().unwrap();
    assert_eq!((players.online, players.max), (2, 20));
    assert_eq!(players.sample.len(), 2);
    assert_eq!(players.sample[1].name, "Steve");
    assert_eq!(
        players.sample[1].id.unwrap().to_string(),
        "8667ba71-b85a-4004-af54-457a9734eed7"
    );
    assert_eq!(
        s.favicon.as_deref(),
        Some("data:image/png;base64,iVBORw0KGgo=")
    );
    assert_eq!(s.enforces_secure_chat, None);
    let latency = s.latency.expect("latency measured");
    assert!(latency >= Duration::from_millis(15), "{latency:?}");
    assert_eq!(s.raw_json, VANILLA_1_8);
}

#[tokio::test]
async fn vanilla_26_default_protocol() {
    let (addr, server) = fake_server(Answer::Json(VANILLA_26_1), Pong::Echo).await;
    let target = TargetAddr::from(addr);
    let s = status(&target, &Connector::new()).await.unwrap();
    let seen = server.await.unwrap().unwrap();

    let newest = GameVersion::ALL.last().unwrap().protocol();
    assert_eq!(
        seen.handshake,
        expected_handshake(newest as u32, "127.0.0.1", addr.port())
    );
    assert_eq!(s.requested_protocol, Some(newest));
    // A server of another version answers with its own number.
    assert_eq!(s.protocol, Some(775));
    assert_eq!(s.echoes_request(), newest == 775);
    assert_eq!(s.game_version(), Some(GameVersion::V26_1));
    assert_eq!(s.description, "A Minecraft Server");
    assert_eq!(s.description_text(), "§aA §lMinecraft§r Server");
    assert_eq!(s.description_json, r#""§aA §lMinecraft§r Server""#);
    assert_eq!(s.enforces_secure_chat, Some(true));
    assert!(s.players.as_ref().unwrap().sample.is_empty());
    assert!(s.latency.is_some());
}

// ---------------------------------------------------------------------------------------------
// Proxy style.

#[tokio::test]
async fn proxy_echoes_requested_protocol() {
    for version in [
        GameVersion::V1_12_2,
        GameVersion::V26_4,
        GameVersion::V26_4_1,
    ] {
        let (addr, server) = fake_server(Answer::Json(PROXY), Pong::Echo).await;
        let opts = StatusOptions::default().with_version(version);
        let s = status_with(&TargetAddr::from(addr), &Connector::new(), &opts)
            .await
            .unwrap();
        server.await.unwrap().unwrap();
        assert_eq!(s.protocol, Some(version.protocol()));
        assert!(s.echoes_request());
        assert_eq!(s.game_version(), Some(version));
        assert_eq!(s.version_name.as_deref(), Some("Velocity 3.4.0-SNAPSHOT"));
        // Numbers as a string and as a float.
        let players = s.players.as_ref().unwrap();
        assert_eq!((players.online, players.max), (123, 500));
        // The entry without a name is dropped, a broken id is `None`.
        assert_eq!(players.sample.len(), 2);
        assert_eq!(players.sample[0].id, Some(uuid::Uuid::nil()));
        assert_eq!(players.sample[1].name, "no id");
        assert_eq!(players.sample[1].id, None);
        assert_eq!(s.description, "Networkmenu.multiplayer");
        assert_eq!(s.prevents_chat_reports, Some(true));
        assert_eq!(s.enforces_secure_chat, None);
        // Unknown fields stay reachable through the raw JSON.
        assert!(s.raw_json.contains(r#""modinfo""#));
    }
}

// ---------------------------------------------------------------------------------------------
// Broken servers.

#[tokio::test]
async fn invalid_json_is_an_error() {
    let (addr, _server) = fake_server(Answer::Json("{not json"), Pong::Echo).await;
    let err = status(&TargetAddr::from(addr), &Connector::new())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, StatusError::InvalidJson { json } if json == "{not json"),
        "{err:?}"
    );

    let (addr, _server) = fake_server(Answer::Json(r#""just a string""#), Pong::Echo).await;
    let err = status(&TargetAddr::from(addr), &Connector::new())
        .await
        .unwrap_err();
    assert!(matches!(err, StatusError::InvalidJson { .. }), "{err:?}");
}

#[tokio::test]
async fn wrong_packet_and_malformed_body() {
    let (addr, _server) = fake_server(Answer::Raw(frame(0x05, &[1, 2, 3])), Pong::Echo).await;
    let err = status(&TargetAddr::from(addr), &Connector::new())
        .await
        .unwrap_err();
    assert!(matches!(err, StatusError::UnexpectedPacket(5)), "{err:?}");

    // A string length past the end of the packet.
    let (addr, _server) = fake_server(Answer::Raw(frame(0x00, &[0x7f, b'{'])), Pong::Echo).await;
    let err = status(&TargetAddr::from(addr), &Connector::new())
        .await
        .unwrap_err();
    assert!(matches!(err, StatusError::Malformed(_)), "{err:?}");
}

#[tokio::test]
async fn closed_before_answer() {
    let (addr, _server) = fake_server(Answer::Close, Pong::Echo).await;
    let err = status(&TargetAddr::from(addr), &Connector::new())
        .await
        .unwrap_err();
    assert!(
        matches!(err, StatusError::Closed | StatusError::Frame(_)),
        "{err:?}"
    );
}

#[tokio::test]
async fn missing_fields_are_tolerated() {
    let (addr, _server) = fake_server(Answer::Json("{}"), Pong::Close).await;
    let s = status(&TargetAddr::from(addr), &Connector::new())
        .await
        .unwrap();
    assert_eq!(s.version_name, None);
    assert_eq!(s.protocol, None);
    assert_eq!(s.game_version(), None);
    assert!(!s.echoes_request());
    assert_eq!(s.players, None);
    assert_eq!(s.description, "");
    assert_eq!(s.description_json, r#""""#);
    assert_eq!(s.favicon, None);
    // Closed after the status response: a success without a latency, like the real client.
    assert_eq!(s.latency, None);
}

// ---------------------------------------------------------------------------------------------
// Slow servers.

#[tokio::test]
async fn slow_server_times_out() {
    let (addr, _server) = fake_server(Answer::Hang, Pong::Echo).await;
    let opts = StatusOptions::default().with_timeout(Duration::from_millis(300));
    let started = std::time::Instant::now();
    let err = status_with(&TargetAddr::from(addr), &Connector::new(), &opts)
        .await
        .unwrap_err();
    assert!(matches!(err, StatusError::Timeout), "{err:?}");
    let took = started.elapsed();
    assert!(took < Duration::from_secs(3), "{took:?}");
}

#[tokio::test]
async fn no_timeout() {
    let (addr, _server) = fake_server(Answer::Json(VANILLA_26_1), Pong::Echo).await;
    let opts = StatusOptions::default().with_timeout(Duration::MAX);
    let s = status_with(&TargetAddr::from(addr), &Connector::new(), &opts)
        .await
        .unwrap();
    assert_eq!(s.protocol, Some(775));
    assert!(s.latency.is_some());
}

#[tokio::test]
async fn missing_pong_keeps_the_status() {
    let (addr, _server) = fake_server(Answer::Json(VANILLA_26_1), Pong::Hang).await;
    let opts = StatusOptions::default().with_timeout(Duration::from_millis(400));
    let s = status_with(&TargetAddr::from(addr), &Connector::new(), &opts)
        .await
        .unwrap();
    assert_eq!(s.protocol, Some(775));
    assert_eq!(s.latency, None);
}

#[tokio::test]
async fn ping_can_be_skipped() {
    let (addr, server) = fake_server(Answer::Json(VANILLA_26_1), Pong::Close).await;
    let opts = StatusOptions::default().with_ping(false);
    let s = status_with(&TargetAddr::from(addr), &Connector::new(), &opts)
        .await
        .unwrap();
    let seen = server.await.unwrap().unwrap();
    assert_eq!(s.latency, None);
    assert!(seen.ping.is_none());
}

// ---------------------------------------------------------------------------------------------
// The connector's paths: local resolver (direct) and SOCKS5 with remote DNS.

/// Resolves every name to one fixed address and counts the lookups.
struct Fixed(SocketAddr, Arc<AtomicUsize>);

impl Resolve for Fixed {
    fn resolve<'a>(&'a self, _host: &'a str, _port: u16) -> ResolveFuture<'a> {
        self.1.fetch_add(1, Ordering::SeqCst);
        let addr = self.0;
        Box::pin(async move { Ok(vec![addr]) })
    }
}

#[tokio::test]
async fn direct_through_the_connectors_resolver() {
    let (addr, server) = fake_server(Answer::Json(VANILLA_1_8), Pong::Echo).await;
    let lookups = Arc::new(AtomicUsize::new(0));
    let connector = Connector::new().with_resolver(Arc::new(Fixed(addr, lookups.clone())));
    // The name is resolved by the connector's resolver; the port is the target's (no SRV).
    let target = TargetAddr::new("status.example.net", addr.port()).unwrap();
    let s = status(&target, &connector).await.unwrap();
    let seen = server.await.unwrap().unwrap();
    assert_eq!(lookups.load(Ordering::SeqCst), 1);
    let newest = GameVersion::ALL.last().unwrap().protocol() as u32;
    assert_eq!(
        seen.handshake,
        expected_handshake(newest, "status.example.net", addr.port())
    );
    assert_eq!(s.protocol, Some(47));
}

/// A SOCKS5 proxy (no authentication) that checks the CONNECT target and then serves the status
/// exchange itself, as if it had forwarded to the server.
async fn socks_status_proxy() -> (SocketAddr, JoinHandle<io::Result<(String, u16, Seen)>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut s, _) = listener.accept().await?;
        assert_eq!(s.read_u8().await?, 5);
        let n = s.read_u8().await? as usize;
        let mut methods = vec![0; n];
        s.read_exact(&mut methods).await?;
        assert!(methods.contains(&0));
        s.write_all(&[5, 0]).await?;
        let mut head = [0u8; 4];
        s.read_exact(&mut head).await?;
        assert_eq!(
            head,
            [5, 1, 0, 3],
            "CONNECT with a domain name (remote DNS)"
        );
        let len = s.read_u8().await? as usize;
        let mut host = vec![0; len];
        s.read_exact(&mut host).await?;
        let port = s.read_u16().await?;
        s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        let seen = serve_status(s, Answer::Json(PROXY), Pong::Echo).await?;
        Ok((String::from_utf8(host).unwrap(), port, seen))
    });
    (addr, task)
}

#[tokio::test]
async fn through_socks5_with_remote_dns() {
    let (proxy_addr, proxy) = socks_status_proxy().await;
    let lookups = Arc::new(AtomicUsize::new(0));
    let proxy_url: Socks5Proxy = format!("socks5h://{proxy_addr}").parse().unwrap();
    let connector = Connector::new()
        .with_proxy(proxy_url)
        .with_policy(ProxyPolicy::RequireProxy)
        .with_resolver(Arc::new(Fixed(proxy_addr, lookups.clone())));
    let target = TargetAddr::new("play.example.org", 25570).unwrap();
    let opts = StatusOptions::default().with_version(GameVersion::V1_16_5);
    let s = status_with(&target, &connector, &opts).await.unwrap();
    let (host, port, seen) = proxy.await.unwrap().unwrap();
    assert_eq!((host.as_str(), port), ("play.example.org", 25570));
    // The proxy is an IP literal and the target goes to the proxy by name: nothing resolved.
    assert_eq!(lookups.load(Ordering::SeqCst), 0);
    assert_eq!(
        seen.handshake,
        expected_handshake(754, "play.example.org", 25570)
    );
    assert_eq!(s.game_version(), Some(GameVersion::V1_16_5));
    assert!(s.latency.is_some());
}

#[tokio::test]
async fn proxy_policy_is_honoured() {
    // RequireProxy without a proxy: refused before anything is sent.
    let connector = Connector::new().with_policy(ProxyPolicy::RequireProxy);
    let target = TargetAddr::new("play.example.org", 25565).unwrap();
    let err = status(&target, &connector).await.unwrap_err();
    assert!(matches!(err, StatusError::Connect(_)), "{err:?}");
}

// ---------------------------------------------------------------------------------------------
// Parsing and version detection without a socket.

#[test]
fn parse_odd_documents() {
    // Description object with legacy codes in `text`, numbers out of range, wrong types.
    let s = ServerStatus::parse(
        r#"{"description":{"text":"§4Hi","extra":["!",{"text":" there"}]},"version":{"name":7,"protocol":99999999999},"players":{"online":1},"favicon":5,"enforcesSecureChat":"yes"}"#,
    )
    .unwrap();
    assert_eq!(s.description, "Hi! there");
    assert_eq!(s.description_text(), "§4Hi! there");
    assert_eq!(s.version_name, None);
    assert_eq!(s.protocol, None);
    assert_eq!(s.players, None, "max missing: dropped like the real client");
    assert_eq!(s.favicon, None);
    assert_eq!(s.enforces_secure_chat, None);
    assert_eq!(s.latency, None);
    assert_eq!(s.requested_protocol, None);

    // Maintenance-style answer: protocol -1 with a free text.
    let s = ServerStatus::parse(
        r#"{"version":{"name":"§cMaintenance","protocol":-1},"description":null}"#,
    )
    .unwrap();
    assert_eq!(s.protocol, Some(-1));
    assert_eq!(s.game_version(), None);
    assert_eq!(s.description, "");

    assert!(ServerStatus::parse("[]").is_err());
    assert!(ServerStatus::parse("").is_err());
}

#[test]
fn from_protocol_round_trips() {
    for &v in GameVersion::ALL {
        assert_eq!(GameVersion::from_protocol(v.protocol()), Some(v), "{v}");
    }
    assert_eq!(GameVersion::from_protocol(47), Some(GameVersion::V1_8_9));
    assert_eq!(GameVersion::from_protocol(338), Some(GameVersion::V1_12_1));
    assert_eq!(GameVersion::from_protocol(754), Some(GameVersion::V1_16_5));
    assert_eq!(GameVersion::from_protocol(775), Some(GameVersion::V26_1));
    assert_eq!(GameVersion::from_protocol(778), Some(GameVersion::V26_4));
    assert_eq!(GameVersion::from_protocol(779), Some(GameVersion::V26_4_1));
    for unknown in [-1, 0, 5, 107, 339, 752, 763, 774, 780] {
        assert_eq!(GameVersion::from_protocol(unknown), None, "{unknown}");
    }
    const V: Option<GameVersion> = GameVersion::from_protocol(340);
    assert_eq!(V, Some(GameVersion::V1_12_2));
}
