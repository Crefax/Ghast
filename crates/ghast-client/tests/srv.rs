//! SRV redirects end to end: the client is given the name players type (port 25565), the
//! connector's SRV resolver sends it to another host and port, and the handshake the fake
//! server receives carries what the real client of that version sends (see
//! `ghast_auth::connect`'s "SRV records" section). Byte for byte; no real DNS is asked.

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghast_auth::connect::{Resolve, ResolveFuture};
use ghast_auth::srv::SrvFuture;
use ghast_client::connect::{Connector, ResolveSrv, SrvRecord, TargetAddr};
use ghast_client::status::{StatusOptions, status_with};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};

/// Resolves every name to 127.0.0.1, recording the names.
#[derive(Default)]
struct Loopback(Mutex<Vec<String>>);

impl Resolve for Loopback {
    fn resolve<'a>(&'a self, host: &'a str, port: u16) -> ResolveFuture<'a> {
        self.0.lock().unwrap().push(host.to_owned());
        Box::pin(async move { Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))]) })
    }
}

/// `_minecraft._tcp.play.test` → `game.test.:<port>`.
struct Redirect(u16);

impl ResolveSrv for Redirect {
    fn resolve_srv<'a>(&'a self, name: &'a str) -> SrvFuture<'a> {
        let records = match name {
            "_minecraft._tcp.play.test" => vec![SrvRecord {
                priority: 0,
                weight: 0,
                port: self.0,
                target: "game.test.".into(),
            }],
            _ => Vec::new(),
        };
        Box::pin(async move { Ok(records) })
    }
}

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
    Err(io::ErrorKind::InvalidData.into())
}

/// The handshake frame as the real client writes it (uncompressed, packet id 0).
fn handshake(protocol: i32, host: &str, port: u16, intent: u32) -> Vec<u8> {
    let mut body = vec![0];
    varint(protocol as u32, &mut body);
    varint(host.len() as u32, &mut body);
    body.extend_from_slice(host.as_bytes());
    body.extend_from_slice(&port.to_be_bytes());
    varint(intent, &mut body);
    let mut frame = Vec::new();
    varint(body.len() as u32, &mut frame);
    frame.extend_from_slice(&body);
    frame
}

/// A server that takes one connection, reads its first frame and closes.
async fn first_frame() -> (u16, tokio::task::JoinHandle<Vec<u8>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let len = read_varint(&mut s).await.unwrap();
        let mut body = vec![0u8; len as usize];
        s.read_exact(&mut body).await.unwrap();
        let mut frame = Vec::new();
        varint(len, &mut frame);
        frame.extend_from_slice(&body);
        frame
    });
    (port, task)
}

fn connector(port: u16, local: Arc<Loopback>) -> Connector {
    Connector::new()
        .with_resolver(local)
        .with_srv_resolver(Some(Arc::new(Redirect(port))))
}

fn typed() -> TargetAddr {
    TargetAddr::new("play.test", 25565).unwrap()
}

#[cfg(any(feature = "v1_8", feature = "v26_1", feature = "v26_4"))]
async fn login_handshake(version: ghast_client::GameVersion) -> (u16, Vec<u8>, Vec<String>) {
    use ghast_client::{Account, Client, Idle};
    let (port, server) = first_frame().await;
    let local = Arc::new(Loopback::default());
    let client = Client::new(typed(), version, Account::offline("Tester").unwrap())
        .connector(connector(port, local.clone()))
        .login_timeout(Duration::from_secs(5));
    // The server closes after the handshake: the session ends with an error, the frame is in.
    let _ = client.run(&mut Idle).await;
    let names = local.0.lock().unwrap().clone();
    (port, server.await.unwrap(), names)
}

#[cfg(feature = "v1_8")]
#[tokio::test]
async fn v1_8_9_login_names_the_record() {
    let (port, frame, names) = login_handshake(ghast_client::GameVersion::V1_8_9).await;
    assert_eq!(frame, handshake(47, "game.test.", port, 2));
    // The typed name was never resolved, only the record's target.
    assert_eq!(names, ["game.test."]);
}

#[cfg(feature = "v26_1")]
#[tokio::test]
async fn v26_1_login_names_the_record() {
    let (port, frame, _) = login_handshake(ghast_client::GameVersion::V26_1).await;
    assert_eq!(frame, handshake(775, "game.test.", port, 2));
}

#[cfg(feature = "v26_4")]
#[tokio::test]
async fn v26_4_login_adds_the_origin() {
    let (port, frame, _) = login_handshake(ghast_client::GameVersion::V26_4).await;
    assert_eq!(
        frame,
        handshake(778, "game.test.?_o=play.test%3A25565", port, 2)
    );
}

#[cfg(feature = "v26_4")]
#[tokio::test]
async fn v26_4_login_keeps_own_properties_before_the_origin() {
    use ghast_client::{Account, Client, GameVersion, Idle};
    use ghast_protocol::login::HostProperties;
    let (port, server) = first_frame().await;
    let client = Client::new(
        typed(),
        GameVersion::V26_4,
        Account::offline("Tester").unwrap(),
    )
    .connector(connector(port, Arc::new(Loopback::default())))
    .host_properties(HostProperties::from_pairs([("_id", "abc")]))
    .login_timeout(Duration::from_secs(5));
    let _ = client.run(&mut Idle).await;
    assert_eq!(
        server.await.unwrap(),
        handshake(778, "game.test.?_id=abc&_o=play.test%3A25565", port, 2)
    );
}

async fn status_handshake(protocol: i32) -> (u16, Vec<u8>) {
    let (port, server) = first_frame().await;
    let options = StatusOptions::default()
        .with_protocol(protocol)
        .with_timeout(Duration::from_secs(5));
    let _ = status_with(
        &typed(),
        &connector(port, Arc::new(Loopback::default())),
        &options,
    )
    .await;
    (port, server.await.unwrap())
}

#[tokio::test]
async fn status_ping_handshake_per_version() {
    // Up to 1.16.5: the record's target.
    let (port, frame) = status_handshake(47).await;
    assert_eq!(frame, handshake(47, "game.test.", port, 1));
    let (port, frame) = status_handshake(754).await;
    assert_eq!(frame, handshake(754, "game.test.", port, 1));
    // 26.1 – 26.3: the typed address.
    let (_, frame) = status_handshake(775).await;
    assert_eq!(frame, handshake(775, "play.test", 25565, 1));
    // 26.4: like its login.
    let (port, frame) = status_handshake(778).await;
    assert_eq!(
        frame,
        handshake(778, "game.test.?_o=play.test%3A25565", port, 1)
    );
}

#[tokio::test]
async fn without_a_record_the_typed_address_is_sent() {
    let (port, server) = first_frame().await;
    let typed = TargetAddr::new("plain.test", port).unwrap();
    let options = StatusOptions::default()
        .with_protocol(778)
        .with_timeout(Duration::from_secs(5));
    let _ = status_with(
        &typed,
        &connector(1, Arc::new(Loopback::default())),
        &options,
    )
    .await;
    assert_eq!(server.await.unwrap(), handshake(778, "plain.test", port, 1));
}
