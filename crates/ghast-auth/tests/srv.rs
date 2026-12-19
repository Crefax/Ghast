//! SRV lookups: the built-in DNS client against a fake name server on localhost (UDP and TCP),
//! the connector's use of the answer, and the guarantee that a proxied target never reaches a
//! local resolver. No real name server is ever asked.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ghast_auth::connect::{
    ConnectError, Connector, ProxyPolicy, Resolve, ResolveFuture, TargetAddr,
};
use ghast_auth::socks5::Socks5Proxy;
use ghast_auth::srv::{DnsSrvResolver, ResolveSrv, SrvFuture, SrvRecord};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

// ---------------------------------------------------------------------------------------------
// A fake name server.

/// What the fake name server answers.
#[derive(Clone)]
enum Behaviour {
    /// These records (priority, weight, port, target); the second and later targets reuse the
    /// first target's bytes through a compression pointer when they end with it.
    Records(Vec<(u16, u16, u16, &'static str)>),
    /// The UDP answer is truncated (no records, TC set); TCP gives the records.
    Truncated(Vec<(u16, u16, u16, &'static str)>),
    /// Rcode only, no records.
    Rcode(u8),
    /// The right id, then bytes that are no DNS message.
    Garbage,
    /// Never answers.
    Silent,
}

#[derive(Default)]
struct Counts {
    udp: AtomicUsize,
    tcp: AtomicUsize,
    /// The question names seen (decoded).
    names: Mutex<Vec<String>>,
}

fn encode_name(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.trim_end_matches('.').split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out
}

fn question_name(q: &[u8]) -> String {
    let mut pos = 12;
    let mut labels = Vec::new();
    while q[pos] != 0 {
        let len = q[pos] as usize;
        labels.push(String::from_utf8(q[pos + 1..pos + 1 + len].to_vec()).unwrap());
        pos += 1 + len;
    }
    labels.join(".")
}

/// A response to `query`: the question echoed, then the records (owner = pointer to the
/// question name).
fn response(
    query: &[u8],
    truncated: bool,
    rcode: u8,
    records: &[(u16, u16, u16, &str)],
) -> Vec<u8> {
    let question = &query[12..];
    let mut flags: u16 = 0x8180 | u16::from(rcode);
    if truncated {
        flags |= 0x0200;
    }
    let mut m = Vec::new();
    m.extend_from_slice(&query[..2]);
    m.extend_from_slice(&flags.to_be_bytes());
    m.extend_from_slice(&[0, 1]);
    m.extend_from_slice(&(records.len() as u16).to_be_bytes());
    m.extend_from_slice(&[0, 0, 0, 0]);
    m.extend_from_slice(question);
    // Where the first target's labels start, and the target itself (for compression).
    let mut first_target: Option<(usize, String)> = None;
    for &(priority, weight, port, target) in records {
        m.extend_from_slice(&[0xC0, 12]);
        m.extend_from_slice(&33u16.to_be_bytes());
        m.extend_from_slice(&1u16.to_be_bytes());
        m.extend_from_slice(&300u32.to_be_bytes());
        let mut rdata = Vec::new();
        rdata.extend_from_slice(&priority.to_be_bytes());
        rdata.extend_from_slice(&weight.to_be_bytes());
        rdata.extend_from_slice(&port.to_be_bytes());
        let target_at = m.len() + 2 + rdata.len();
        match &first_target {
            Some((at, first)) if target != first && target.ends_with(first.as_str()) => {
                // "<prefix>.<first>": the prefix labels, then a pointer to the first target.
                let prefix = &target[..target.len() - first.len()];
                for label in prefix.trim_end_matches('.').split('.') {
                    rdata.push(label.len() as u8);
                    rdata.extend_from_slice(label.as_bytes());
                }
                rdata.extend_from_slice(&[0xC0 | (*at >> 8) as u8, *at as u8]);
            }
            _ => {
                if first_target.is_none() {
                    first_target = Some((target_at, target.to_owned()));
                }
                rdata.extend_from_slice(&encode_name(target));
            }
        }
        m.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        m.extend_from_slice(&rdata);
    }
    m
}

fn answer(query: &[u8], behaviour: &Behaviour, over_tcp: bool) -> Option<Vec<u8>> {
    match behaviour {
        Behaviour::Records(r) => Some(response(query, false, 0, r)),
        Behaviour::Truncated(r) if over_tcp => Some(response(query, false, 0, r)),
        Behaviour::Truncated(_) => Some(response(query, true, 0, &[])),
        Behaviour::Rcode(code) => Some(response(query, false, *code, &[])),
        Behaviour::Garbage => {
            let mut m = query[..2].to_vec();
            m.extend_from_slice(&[0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0, 0xC0, 0xFF, 0xEE]);
            Some(m)
        }
        Behaviour::Silent => None,
    }
}

/// Starts a fake name server on one localhost port, UDP and TCP.
async fn fake_dns(behaviour: Behaviour) -> (SocketAddr, Arc<Counts>) {
    let (udp, tcp) = loop {
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = udp.local_addr().unwrap();
        if let Ok(tcp) = TcpListener::bind(addr).await {
            break (udp, tcp);
        }
    };
    let addr = udp.local_addr().unwrap();
    let counts = Arc::new(Counts::default());
    let (c, b) = (counts.clone(), behaviour.clone());
    tokio::spawn(async move {
        let mut buf = [0u8; 1500];
        while let Ok((n, from)) = udp.recv_from(&mut buf).await {
            c.udp.fetch_add(1, Ordering::SeqCst);
            c.names.lock().unwrap().push(question_name(&buf[..n]));
            if let Some(a) = answer(&buf[..n], &b, false) {
                udp.send_to(&a, from).await.unwrap();
            }
        }
    });
    let c = counts.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = tcp.accept().await {
            c.tcp.fetch_add(1, Ordering::SeqCst);
            let b = behaviour.clone();
            tokio::spawn(async move {
                let len = s.read_u16().await.unwrap() as usize;
                let mut q = vec![0u8; len];
                s.read_exact(&mut q).await.unwrap();
                if let Some(a) = answer(&q, &b, true) {
                    s.write_all(&(a.len() as u16).to_be_bytes()).await.unwrap();
                    s.write_all(&a).await.unwrap();
                }
                let _ = s.read_u8().await;
            });
        }
    });
    (addr, counts)
}

fn record(priority: u16, weight: u16, port: u16, target: &str) -> SrvRecord {
    SrvRecord {
        priority,
        weight,
        port,
        target: target.to_owned(),
    }
}

fn resolver(servers: &[SocketAddr]) -> DnsSrvResolver {
    DnsSrvResolver::with_nameservers(servers.to_vec()).with_timeout(Duration::from_millis(300))
}

const NAME: &str = "_minecraft._tcp.play.test";

// ---------------------------------------------------------------------------------------------
// The DNS client.

#[tokio::test]
async fn records_in_answer_order_with_absolute_targets() {
    let (dns, counts) = fake_dns(Behaviour::Records(vec![
        (10, 5, 25570, "game.test"),
        (0, 0, 25571, "backup.game.test"),
    ]))
    .await;
    let records = resolver(&[dns]).resolve_srv(NAME).await.unwrap();
    // Answer order (not priority order), targets absolute, the second one decompressed.
    assert_eq!(
        records,
        vec![
            record(10, 5, 25570, "game.test."),
            record(0, 0, 25571, "backup.game.test."),
        ]
    );
    assert_eq!(counts.names.lock().unwrap().as_slice(), [NAME]);
    assert_eq!(counts.tcp.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn no_record() {
    for code in [0, 3] {
        let (dns, _) = fake_dns(Behaviour::Rcode(code)).await;
        assert!(resolver(&[dns]).resolve_srv(NAME).await.unwrap().is_empty());
    }
    let (dns, _) = fake_dns(Behaviour::Rcode(2)).await;
    assert!(resolver(&[dns]).resolve_srv(NAME).await.is_err());
}

#[tokio::test]
async fn truncated_answer_is_asked_again_over_tcp() {
    let (dns, counts) = fake_dns(Behaviour::Truncated(vec![(0, 0, 25570, "game.test")])).await;
    let records = resolver(&[dns]).resolve_srv(NAME).await.unwrap();
    assert_eq!(records, vec![record(0, 0, 25570, "game.test.")]);
    assert_eq!(counts.udp.load(Ordering::SeqCst), 1);
    assert_eq!(counts.tcp.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn garbage_is_an_error() {
    let (dns, _) = fake_dns(Behaviour::Garbage).await;
    let e = resolver(&[dns]).resolve_srv(NAME).await.unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
}

#[tokio::test]
async fn silent_server_times_out_and_the_next_one_answers() {
    let (silent, _) = fake_dns(Behaviour::Silent).await;
    let started = Instant::now();
    let e = resolver(&[silent]).resolve_srv(NAME).await.unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(2));

    let (good, _) = fake_dns(Behaviour::Records(vec![(0, 0, 1, "game.test")])).await;
    let records = resolver(&[silent, good]).resolve_srv(NAME).await.unwrap();
    assert_eq!(records, vec![record(0, 0, 1, "game.test.")]);
}

#[tokio::test]
async fn no_nameserver_means_no_record() {
    assert!(resolver(&[]).resolve_srv(NAME).await.unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------------
// The connector.

/// Resolves every name to 127.0.0.1 and counts the calls.
#[derive(Default)]
struct LoopbackResolver {
    calls: Mutex<Vec<String>>,
}

impl Resolve for LoopbackResolver {
    fn resolve<'a>(&'a self, host: &'a str, port: u16) -> ResolveFuture<'a> {
        self.calls.lock().unwrap().push(host.to_owned());
        Box::pin(async move { Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))]) })
    }
}

/// A fixed answer, counting the questions.
struct FixedSrv {
    records: Vec<SrvRecord>,
    asked: Mutex<Vec<String>>,
}

impl FixedSrv {
    fn new(records: Vec<SrvRecord>) -> Arc<Self> {
        Arc::new(Self {
            records,
            asked: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl ResolveSrv for FixedSrv {
    fn resolve_srv<'a>(&'a self, name: &'a str) -> SrvFuture<'a> {
        self.asked.lock().unwrap().push(name.to_owned());
        let records = self.records.clone();
        Box::pin(async move { Ok(records) })
    }
}

fn typed(host: &str, port: u16) -> TargetAddr {
    TargetAddr::new(host, port).unwrap()
}

#[tokio::test]
async fn direct_connect_follows_the_record() {
    let game = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = game.local_addr().unwrap().port();
    let (dns, counts) = fake_dns(Behaviour::Records(vec![
        (0, 0, port, "game.test"),
        (0, 0, 1, "other.test"),
    ]))
    .await;
    let local = Arc::new(LoopbackResolver::default());
    let connector = Connector::new()
        .with_resolver(local.clone())
        .with_srv_resolver(Some(Arc::new(resolver(&[dns]))));
    let conn = connector
        .connect_server(&typed("play.test", 25565))
        .await
        .unwrap();
    // The first record, its target kept absolute.
    assert_eq!(conn.address, typed("game.test.", port));
    assert_eq!(conn.stream.peer_addr().unwrap(), game.local_addr().unwrap());
    game.accept().await.unwrap();
    assert_eq!(counts.names.lock().unwrap().as_slice(), [NAME]);
    // Only the record's target was resolved, never the typed name.
    assert_eq!(local.calls.lock().unwrap().as_slice(), ["game.test."]);
}

#[tokio::test]
async fn only_port_25565_and_only_names_are_looked_up() {
    let game = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = game.local_addr().unwrap().port();
    let srv = FixedSrv::new(vec![record(0, 0, 1, "elsewhere.test.")]);
    let connector = Connector::new()
        .with_resolver(Arc::new(LoopbackResolver::default()))
        .with_srv_resolver(Some(srv.clone()));
    let conn = connector
        .connect_server(&typed("play.test", port))
        .await
        .unwrap();
    assert_eq!(conn.address, typed("play.test", port));
    let ip = TargetAddr::Ip(SocketAddr::from(([127, 0, 0, 1], 25565)));
    assert_eq!(connector.resolve_server(&ip).await.unwrap(), ip);
    assert!(srv.asked().is_empty());
    // An explicit :25565 is looked up like the default port (the real client cannot tell).
    assert_eq!(
        connector
            .resolve_server(&typed("play.test", 25565))
            .await
            .unwrap(),
        typed("elsewhere.test.", 1)
    );
}

#[tokio::test]
async fn failed_lookups_connect_to_the_typed_address() {
    let (garbage, _) = fake_dns(Behaviour::Garbage).await;
    let (silent, _) = fake_dns(Behaviour::Silent).await;
    let (none, _) = fake_dns(Behaviour::Rcode(3)).await;
    let (bad_target, _) = fake_dns(Behaviour::Records(vec![(0, 0, 1, "bad\u{1}name")])).await;
    for dns in [garbage, silent, none, bad_target] {
        let connector = Connector::new()
            .with_srv_resolver(Some(Arc::new(
                DnsSrvResolver::with_nameservers(vec![dns]).with_timeout(Duration::from_secs(5)),
            )))
            .with_srv_timeout(Duration::from_millis(300));
        let started = Instant::now();
        let t = typed("play.test", 25565);
        assert_eq!(connector.resolve_server(&t).await.unwrap(), t);
        // The connector's own limit holds even when the resolver would wait longer.
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}

#[tokio::test]
async fn without_srv_nothing_is_asked() {
    let srv = FixedSrv::new(vec![record(0, 0, 1, "elsewhere.test.")]);
    let connector = Connector::new()
        .with_srv_resolver(Some(srv.clone()))
        .with_proxied_srv_resolver(Some(srv.clone()))
        .without_srv();
    let t = typed("play.test", 25565);
    assert_eq!(connector.resolve_server(&t).await.unwrap(), t);
    assert!(srv.asked().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Proxied routes.

/// A SOCKS5 proxy without authentication that records each CONNECT's domain and port, then
/// relays the connection to `upstream` (or holds it open when `None`).
async fn mock_proxy(upstream: Option<SocketAddr>) -> (SocketAddr, Arc<Mutex<Vec<(String, u16)>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let s = s.clone();
            tokio::spawn(async move {
                let mut head = [0u8; 2];
                c.read_exact(&mut head).await.unwrap();
                let mut methods = vec![0u8; head[1] as usize];
                c.read_exact(&mut methods).await.unwrap();
                c.write_all(&[5, 0]).await.unwrap();
                let mut req = [0u8; 4];
                c.read_exact(&mut req).await.unwrap();
                assert_eq!(req[3], 3, "the proxy must get a domain name");
                let len = c.read_u8().await.unwrap() as usize;
                let mut name = vec![0u8; len];
                c.read_exact(&mut name).await.unwrap();
                let port = c.read_u16().await.unwrap();
                s.lock()
                    .unwrap()
                    .push((String::from_utf8(name).unwrap(), port));
                c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                match upstream {
                    Some(up) => {
                        let mut up = TcpStream::connect(up).await.unwrap();
                        let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
                    }
                    None => {
                        let _ = c.read_u8().await;
                    }
                }
            });
        }
    });
    (addr, seen)
}

fn proxy(addr: SocketAddr) -> Socks5Proxy {
    format!("socks5h://{addr}").parse().unwrap()
}

#[tokio::test]
async fn proxied_target_never_reaches_a_local_resolver() {
    let (proxy_addr, seen) = mock_proxy(None).await;
    let local = Arc::new(LoopbackResolver::default());
    let direct_srv = FixedSrv::new(vec![record(0, 0, 1, "leak.test.")]);
    let connector = Connector::new()
        .with_proxy(proxy(proxy_addr))
        .with_policy(ProxyPolicy::RequireProxy)
        .with_resolver(local.clone())
        .with_srv_resolver(Some(direct_srv.clone()));
    let conn = connector
        .connect_server(&typed("play.test", 25565))
        .await
        .unwrap();
    assert_eq!(conn.address, typed("play.test", 25565));
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        [("play.test".to_owned(), 25565)]
    );
    // Neither the address resolver nor the (local) SRV resolver heard of the target.
    assert!(local.calls.lock().unwrap().is_empty());
    assert!(direct_srv.asked().is_empty());
}

#[tokio::test]
async fn proxied_srv_is_opt_in_and_the_record_goes_to_the_proxy() {
    let (proxy_addr, seen) = mock_proxy(None).await;
    let local = Arc::new(LoopbackResolver::default());
    let direct_srv = FixedSrv::new(vec![record(0, 0, 1, "leak.test.")]);
    let proxied_srv = FixedSrv::new(vec![record(0, 0, 25570, "game.test.")]);
    let connector = Connector::new()
        .with_proxy(proxy(proxy_addr))
        .with_policy(ProxyPolicy::RequireProxy)
        .with_resolver(local.clone())
        .with_srv_resolver(Some(direct_srv.clone()))
        .with_proxied_srv_resolver(Some(proxied_srv.clone()));
    let conn = connector
        .connect_server(&typed("play.test", 25565))
        .await
        .unwrap();
    assert_eq!(conn.address, typed("game.test.", 25570));
    assert_eq!(proxied_srv.asked(), [NAME]);
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        [("game.test.".to_owned(), 25570)]
    );
    assert!(local.calls.lock().unwrap().is_empty());
    assert!(direct_srv.asked().is_empty());
}

#[tokio::test]
async fn a_record_never_turns_a_proxied_route_direct() {
    let (proxy_addr, seen) = mock_proxy(None).await;
    let local = Arc::new(LoopbackResolver::default());
    let t = typed("play.test", 25565);
    // Targets the policy would connect to directly, past the proxy.
    for target in ["localhost.", "10.1.2.3", "192.168.1.2"] {
        let srv = FixedSrv::new(vec![record(0, 0, 6379, target)]);
        let connector = Connector::new()
            .with_proxy(proxy(proxy_addr))
            .with_policy(ProxyPolicy::RequireProxyExceptLocal)
            .with_resolver(local.clone())
            .with_proxied_srv_resolver(Some(srv.clone()));
        assert_eq!(connector.resolve_server(&t).await.unwrap(), t, "{target}");
        assert_eq!(srv.asked(), [NAME]);
        let conn = connector.connect_server(&t).await.unwrap();
        assert_eq!(conn.address, t, "{target}");
    }
    // Every connect went through the proxy to the typed name; nothing was resolved locally.
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        vec![("play.test".to_owned(), 25565); 3]
    );
    assert!(local.calls.lock().unwrap().is_empty());
    // A record the policy also proxies is still followed.
    let srv = FixedSrv::new(vec![record(0, 0, 25570, "game.test.")]);
    let connector = Connector::new()
        .with_proxy(proxy(proxy_addr))
        .with_policy(ProxyPolicy::RequireProxyExceptLocal)
        .with_proxied_srv_resolver(Some(srv));
    assert_eq!(
        connector.resolve_server(&t).await.unwrap(),
        typed("game.test.", 25570)
    );
}

#[tokio::test]
async fn a_custom_resolver_turns_the_default_srv_off() {
    let srv_on = |c: &Connector| format!("{c:?}").contains(", srv: true,");
    assert!(srv_on(&Connector::new()));
    let local = Arc::new(LoopbackResolver::default());
    assert!(!srv_on(&Connector::new().with_resolver(local.clone())));
    // An explicit SRV resolver stays, whatever the call order.
    let t = typed("play.test", 25565);
    for before in [true, false] {
        let srv = FixedSrv::new(vec![record(0, 0, 1, "elsewhere.test.")]);
        let connector = if before {
            Connector::new()
                .with_srv_resolver(Some(srv.clone()))
                .with_resolver(local.clone())
        } else {
            Connector::new()
                .with_resolver(local.clone())
                .with_srv_resolver(Some(srv.clone()))
        };
        assert_eq!(
            connector.resolve_server(&t).await.unwrap(),
            typed("elsewhere.test.", 1)
        );
        assert_eq!(srv.asked(), [NAME]);
    }
    // `without_srv` before a custom resolver stays off too.
    assert!(!srv_on(
        &Connector::new().without_srv().with_resolver(local)
    ));
}

#[tokio::test]
async fn refused_route_asks_nothing() {
    let srv = FixedSrv::new(vec![record(0, 0, 1, "elsewhere.test.")]);
    let connector = Connector::new()
        .with_policy(ProxyPolicy::RequireProxy)
        .with_srv_resolver(Some(srv.clone()))
        .with_proxied_srv_resolver(Some(srv.clone()));
    let e = connector
        .connect_server(&typed("play.test", 25565))
        .await
        .unwrap_err();
    assert!(matches!(e, ConnectError::ProxyRequired(_)), "{e}");
    assert!(srv.asked().is_empty());
}

// ---------------------------------------------------------------------------------------------
// DNS-over-HTTPS (plain HTTP to a local stub; the wire format and the proxy route are the same).

#[cfg(feature = "dns-over-https")]
mod doh {
    use super::*;
    use ghast_auth::srv::DohSrvResolver;

    /// An HTTP stub answering one RFC 8484 POST per connection; records each request's
    /// first line and content type.
    async fn doh_stub(
        records: Vec<(u16, u16, u16, &'static str)>,
    ) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
        doh_stub_padded(records, 0, true).await
    }

    /// [`doh_stub`] with `pad` zero bytes after the (valid) DNS message, with or without a
    /// `content-length` (without: the body ends when the connection closes).
    async fn doh_stub_padded(
        records: Vec<(u16, u16, u16, &'static str)>,
        pad: usize,
        length_header: bool,
    ) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                let s = s.clone();
                let records = records.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    let (head_end, len) = loop {
                        let n = c.read(&mut chunk).await.unwrap();
                        assert!(n > 0, "request cut short");
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                            let len = head
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length:"))
                                .map(|v| v.trim().parse::<usize>().unwrap())
                                .unwrap();
                            break (i + 4, len);
                        }
                    };
                    while buf.len() < head_end + len {
                        let n = c.read(&mut chunk).await.unwrap();
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_lowercase();
                    let first = head.lines().next().unwrap().to_owned();
                    let ctype = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-type:"))
                        .unwrap()
                        .trim()
                        .to_owned();
                    s.lock().unwrap().push(format!("{first} | {ctype}"));
                    let query = &buf[head_end..head_end + len];
                    assert_eq!(&query[..2], &[0, 0], "RFC 8484: id 0");
                    assert_eq!(question_name(query), NAME);
                    let mut body = response(query, false, 0, &records);
                    body.resize(body.len() + pad, 0);
                    let length = if length_header {
                        format!("content-length: {}\r\n", body.len())
                    } else {
                        String::new()
                    };
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/dns-message\r\n\
                         {length}connection: close\r\n\r\n"
                    );
                    c.write_all(reply.as_bytes()).await.unwrap();
                    // The client may hang up once it has seen enough.
                    let _ = c.write_all(&body).await;
                });
            }
        });
        (addr, seen)
    }

    #[tokio::test]
    async fn doh_direct() {
        let (stub, seen) = doh_stub(vec![(0, 0, 25570, "game.test")]).await;
        let doh = DohSrvResolver::new(&format!("http://{stub}/dns-query"), None).unwrap();
        let records = doh.resolve_srv(NAME).await.unwrap();
        assert_eq!(records, vec![record(0, 0, 25570, "game.test.")]);
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            ["post /dns-query http/1.1 | application/dns-message"]
        );
    }

    #[tokio::test]
    async fn doh_through_the_proxy() {
        let (stub, seen) = doh_stub(vec![(0, 0, 25570, "game.test")]).await;
        let (proxy_addr, connects) = mock_proxy(Some(stub)).await;
        let p = proxy(proxy_addr);
        // `doh.test` does not exist locally: only the proxy (remote DNS) can reach it.
        let doh = DohSrvResolver::new(
            &format!("http://doh.test:{}/dns-query", stub.port()),
            Some(&p),
        )
        .unwrap();
        let local = Arc::new(LoopbackResolver::default());
        let connector = Connector::new()
            .with_proxy(p)
            .with_policy(ProxyPolicy::RequireProxy)
            .with_resolver(local.clone())
            .with_proxied_srv_resolver(Some(Arc::new(doh)));
        let resolved = connector
            .resolve_server(&typed("play.test", 25565))
            .await
            .unwrap();
        assert_eq!(resolved, typed("game.test.", 25570));
        assert_eq!(
            connects.lock().unwrap().as_slice(),
            [("doh.test".to_owned(), stub.port())]
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(local.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn doh_answer_is_capped_at_64_kib() {
        for length_header in [true, false] {
            // A valid message plus padding: fine up to 64 KiB in all, refused past it.
            let (stub, _) =
                doh_stub_padded(vec![(0, 0, 25570, "game.test")], 1000, length_header).await;
            let doh = DohSrvResolver::new(&format!("http://{stub}/dns-query"), None).unwrap();
            assert_eq!(
                doh.resolve_srv(NAME).await.unwrap(),
                vec![record(0, 0, 25570, "game.test.")]
            );
            let (stub, _) =
                doh_stub_padded(vec![(0, 0, 25570, "game.test")], 64 * 1024, length_header).await;
            let doh = DohSrvResolver::new(&format!("http://{stub}/dns-query"), None).unwrap();
            let e = doh.resolve_srv(NAME).await.unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
        }
    }

    #[test]
    fn doh_endpoint_must_be_http() {
        assert!(DohSrvResolver::new("ftp://doh.test/", None).is_err());
        assert!(DohSrvResolver::new("not a url", None).is_err());
    }
}
