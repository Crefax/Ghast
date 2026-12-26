//! The download itself against local HTTP servers: the size caps, the redirect rules, the local
//! host refusal, the per-pack time-out, the temp files of `save_to` and a cancelled pack.

use std::sync::Mutex;

use ghast_auth::connect::{ProxyPolicy, Route};
use ghast_auth::socks5::Socks5Proxy;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

/// What the test server does with a request.
#[derive(Clone)]
enum Reply {
    /// 200 with the body; `Content-Length` when `len` (else the body ends with the close).
    Body { body: Vec<u8>, len: bool },
    /// 302 to the `Location`, with `{n}` replaced by the request count.
    Redirect(String),
    /// Reads the request, sends nothing; returns when the client closes.
    Hang,
    /// 200 with `Content-Length` of `head` + `tail`, sends `head`, waits for the gate, sends
    /// `tail`.
    Gated {
        head: Vec<u8>,
        tail: Vec<u8>,
        gate: Arc<tokio::sync::Notify>,
    },
}

/// A test HTTP server: requests seen (heads) and connections the client closed while the
/// server hung.
struct Server {
    port: u16,
    heads: Arc<Mutex<Vec<String>>>,
    closed: Arc<tokio::sync::Notify>,
}

async fn serve(reply: Reply) -> Server {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let heads = Arc::new(Mutex::new(Vec::new()));
    let closed = Arc::new(tokio::sync::Notify::new());
    let (h, c) = (heads.clone(), closed.clone());
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let (h, c, reply) = (h.clone(), c.clone(), reply.clone());
            tokio::spawn(async move {
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(n) = s.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    req.extend_from_slice(&buf[..n]);
                }
                let n = {
                    let mut h = h.lock().unwrap();
                    h.push(String::from_utf8_lossy(&req).into_owned());
                    h.len()
                };
                match reply {
                    Reply::Body { body, len } => {
                        let head = if len {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                        } else {
                            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_owned()
                        };
                        let _ = s.write_all(head.as_bytes()).await;
                        let _ = s.write_all(&body).await;
                        let _ = s.shutdown().await;
                    }
                    Reply::Redirect(to) => {
                        let to = to.replace("{n}", &n.to_string());
                        let head = format!(
                            "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = s.write_all(head.as_bytes()).await;
                        let _ = s.shutdown().await;
                    }
                    Reply::Hang => {
                        while s.read(&mut buf).await.is_ok_and(|n| n > 0) {}
                        c.notify_one();
                    }
                    Reply::Gated { head, tail, gate } => {
                        let h = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            head.len() + tail.len()
                        );
                        let _ = s.write_all(h.as_bytes()).await;
                        let _ = s.write_all(&head).await;
                        let _ = s.flush().await;
                        gate.notified().await;
                        let _ = s.write_all(&tail).await;
                        let _ = s.shutdown().await;
                    }
                }
            });
        }
    });
    Server {
        port,
        heads,
        closed,
    }
}

/// A SOCKS5 proxy without auth that sends every CONNECT to `127.0.0.1:to`.
async fn socks(to: u16) -> TargetAddr {
    socks_logging(to, Arc::default()).await
}

/// [`socks`], recording the host name of every CONNECT that names one.
async fn socks_logging(to: u16, seen: Arc<Mutex<Vec<String>>>) -> TargetAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut g = [0u8; 2];
                s.read_exact(&mut g).await.unwrap();
                let mut m = vec![0u8; usize::from(g[1])];
                s.read_exact(&mut m).await.unwrap();
                s.write_all(&[5, 0]).await.unwrap();
                let mut h = [0u8; 4];
                s.read_exact(&mut h).await.unwrap();
                let skip = match h[3] {
                    3 => usize::from(s.read_u8().await.unwrap()),
                    1 => 4,
                    t => panic!("address type {t}"),
                };
                let mut d = vec![0u8; skip + 2];
                s.read_exact(&mut d).await.unwrap();
                if h[3] == 3 {
                    let name = String::from_utf8_lossy(&d[..skip]).into_owned();
                    seen.lock().unwrap().push(name);
                }
                s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                let mut up = TcpStream::connect(("127.0.0.1", to)).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
            });
        }
    });
    addr
}

fn ctx_with(config: PackDownload, connector: Connector) -> Arc<DownloadCtx> {
    ctx_for(GameVersion::V26_1, config, connector)
}

fn ctx_for(v: GameVersion, config: PackDownload, connector: Connector) -> Arc<DownloadCtx> {
    Arc::new(DownloadCtx::new(
        config,
        connector,
        v,
        headers(v, "Packs", uuid::Uuid::nil()),
    ))
}

/// A resolver with a fixed table that records every name it is asked for.
#[derive(Default)]
struct FakeResolver {
    table: Vec<(&'static str, Vec<std::net::IpAddr>)>,
    asked: Mutex<Vec<String>>,
}

impl ghast_auth::connect::Resolve for FakeResolver {
    fn resolve<'a>(&'a self, host: &'a str, port: u16) -> ghast_auth::connect::ResolveFuture<'a> {
        self.asked.lock().unwrap().push(host.to_owned());
        let found = self
            .table
            .iter()
            .find(|(name, _)| *name == host)
            .map(|(_, ips)| {
                ips.iter()
                    .map(|ip| std::net::SocketAddr::new(*ip, port))
                    .collect()
            })
            .ok_or_else(|| std::io::Error::other("no such host"));
        Box::pin(async move { found })
    }
}

fn ctx(config: PackDownload) -> Arc<DownloadCtx> {
    ctx_with(config, Connector::new())
}

fn job(offer: u32, url: String) -> Job {
    Job {
        offer,
        url,
        hash: None,
    }
}

/// Runs one pack through a batch (with the per-pack time-out).
async fn one(ctx: &Arc<DownloadCtx>, url: String) -> Result<Fetched, String> {
    let mut b = Batch::new(vec![job(0, url)]);
    let mut r = b.run(ctx).await;
    r.results.pop().unwrap().1.map_err(|e| e.reason)
}

fn local() -> PackDownload {
    PackDownload::new().allow_local(true)
}

/// A fresh empty directory under the system temp dir.
fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "ghast-pack-test-{}-{name}-{}",
        std::process::id(),
        temp_name()
    ));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[tokio::test]
async fn the_size_cap_holds_for_announced_and_streamed_sizes() {
    let body = vec![7u8; 1000];
    let announced = serve(Reply::Body {
        body: body.clone(),
        len: true,
    })
    .await;
    let streamed = serve(Reply::Body {
        body: body.clone(),
        len: false,
    })
    .await;
    let capped = ctx(local().max_size(999));
    let e = one(&capped, format!("http://127.0.0.1:{}/p", announced.port))
        .await
        .unwrap_err();
    assert!(e.contains("size 1000 over the limit 999"), "{e}");
    let e = one(&capped, format!("http://127.0.0.1:{}/p", streamed.port))
        .await
        .unwrap_err();
    assert!(e.contains("body over the limit 999"), "{e}");
    // At the cap exactly: fine, both ways.
    let fits = ctx(local().max_size(1000));
    for port in [announced.port, streamed.port] {
        let f = one(&fits, format!("http://127.0.0.1:{port}/p"))
            .await
            .unwrap();
        assert_eq!(f.size, 1000);
    }
}

#[test]
fn local_address_ranges() {
    let local = |s: &str| local_for_download(s.parse().unwrap());
    for ip in [
        // IETF protocol assignments 192.0.0.0/24 and the benchmarking net 198.18.0.0/15.
        "192.0.0.1",
        "192.0.0.255",
        "198.18.0.1",
        "198.19.255.254",
        "::ffff:198.18.0.1",
        // Local-use NAT64 64:ff9b:1::/48 (may translate to private IPv4).
        "64:ff9b:1::a00:1",
        "64:ff9b:1:ffff::1",
    ] {
        assert!(local(ip), "{ip}");
    }
    for ip in [
        "192.0.1.1",
        "191.255.255.255",
        "198.17.255.255",
        "198.20.0.0",
        // The well-known NAT64 prefix only translates to global addresses.
        "64:ff9b::a00:1",
        "64:ff9b:2::1",
        "8.8.8.8",
    ] {
        assert!(!local(ip), "{ip}");
    }
}

#[tokio::test]
async fn local_hosts_are_refused_unless_allowed() {
    let s = serve(Reply::Body {
        body: b"pack".to_vec(),
        len: true,
    })
    .await;
    let strict = ctx(PackDownload::new());
    for host in [
        "127.0.0.1",
        "localhost",
        "[::1]",
        "0.0.0.0",
        "10.1.2.3",
        // Linux connects these to the loopback too.
        "[::ffff:0.0.0.0]",
        "0.1.2.3",
        "[::ffff:127.0.0.1]",
        "[::127.0.0.1]",
        // Carrier-grade NAT (overlay VPNs) and IPv6 site-local.
        "100.64.0.1",
        "100.127.255.254",
        "[::ffff:100.64.0.1]",
        "[fec0::1]",
    ] {
        let e = one(&strict, format!("http://{host}:{}/p", s.port))
            .await
            .unwrap_err();
        assert!(e.contains("local host"), "{host}: {e}");
    }
    assert!(s.heads.lock().unwrap().is_empty(), "nothing was requested");
    one(&ctx(local()), format!("http://127.0.0.1:{}/p", s.port))
        .await
        .unwrap();
    assert_eq!(s.heads.lock().unwrap().len(), 1);

    // A public name (through a proxy) that redirects to a local address: refused before
    // the redirect is followed.
    let target = serve(Reply::Body {
        body: b"secret".to_vec(),
        len: true,
    })
    .await;
    let front = serve(Reply::Redirect(format!(
        "http://127.0.0.1:{}/admin",
        target.port
    )))
    .await;
    let proxy = socks(front.port).await;
    let via = Connector::new()
        .with_proxy(Socks5Proxy::new(proxy))
        .with_policy(ProxyPolicy::custom(|_| Route::Proxy));
    let e = one(
        &ctx_with(PackDownload::new(), via.clone()),
        format!("http://packs.test:{}/p", front.port),
    )
    .await
    .unwrap_err();
    assert_eq!(front.heads.lock().unwrap().len(), 1, "{e}");
    assert!(target.heads.lock().unwrap().is_empty(), "{e}");
}

#[tokio::test]
async fn redirects_keep_the_scheme_and_the_route_and_stop_after_20() {
    let end = serve(Reply::Body {
        body: b"pack".to_vec(),
        len: true,
    })
    .await;
    // One hop on the same route: followed.
    let hop = serve(Reply::Redirect(format!("http://127.0.0.1:{}/p", end.port))).await;
    let f = one(&ctx(local()), format!("http://127.0.0.1:{}/p", hop.port))
        .await
        .unwrap();
    assert_eq!(f.size, 4);
    assert_eq!(end.heads.lock().unwrap().len(), 1);

    // To another scheme: refused (`HttpURLConnection` never follows across protocols).
    let other = serve(Reply::Redirect(format!("https://127.0.0.1:{}/p", end.port))).await;
    assert!(
        one(&ctx(local()), format!("http://127.0.0.1:{}/p", other.port))
            .await
            .is_err()
    );
    assert_eq!(end.heads.lock().unwrap().len(), 1);

    // To a host the policy routes through the proxy, from a direct one: refused.
    let routes = ProxyPolicy::custom(|t| {
        if t.is_local() {
            Route::Direct
        } else {
            Route::Proxy
        }
    });
    let proxy = socks(end.port).await;
    let mixed = Connector::new()
        .with_proxy(Socks5Proxy::new(proxy))
        .with_policy(routes);
    let away = serve(Reply::Redirect(format!("http://packs.test:{}/p", end.port))).await;
    assert!(
        one(
            &ctx_with(local(), mixed),
            format!("http://127.0.0.1:{}/p", away.port)
        )
        .await
        .is_err()
    );
    assert_eq!(end.heads.lock().unwrap().len(), 1);

    // An endless chain: the first URL and 19 redirects are requested, then it fails.
    let lp = serve(Reply::Redirect("/hop{n}".to_owned())).await;
    assert!(
        one(&ctx(local()), format!("http://127.0.0.1:{}/start", lp.port))
            .await
            .is_err()
    );
    assert_eq!(lp.heads.lock().unwrap().len(), 20);
}

#[tokio::test]
async fn a_pack_times_out_and_leaves_no_temp_file() {
    let s = serve(Reply::Gated {
        head: vec![1; 100],
        tail: vec![2; 100],
        gate: Arc::new(tokio::sync::Notify::new()),
    })
    .await;
    let dir = scratch("timeout");
    let c = ctx(local()
        .timeout(Duration::from_millis(300))
        .save_to(dir.clone()));
    let t0 = std::time::Instant::now();
    let e = one(&c, format!("http://127.0.0.1:{}/p", s.port))
        .await
        .unwrap_err();
    assert_eq!(e, "timed out");
    assert!(t0.elapsed() < Duration::from_secs(5));
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two sessions (offer numbers both 0) saving into one directory at the same time: each
/// writes its own temp file and each saved file holds exactly its body.
#[tokio::test]
async fn sessions_sharing_a_save_dir_do_not_mix_their_files() {
    let gate = Arc::new(tokio::sync::Notify::new());
    let (a_head, a_tail) = (vec![b'a'; 3000], vec![b'A'; 3000]);
    let slow = serve(Reply::Gated {
        head: a_head.clone(),
        tail: a_tail.clone(),
        gate: gate.clone(),
    })
    .await;
    let b_body = vec![b'b'; 5000];
    let fast = serve(Reply::Body {
        body: b_body.clone(),
        len: true,
    })
    .await;
    let dir = scratch("shared");
    let (c1, c2) = (
        ctx(local().save_to(dir.clone())),
        ctx(local().save_to(dir.clone())),
    );
    let first = {
        let c1 = c1.clone();
        let url = format!("http://127.0.0.1:{}/p", slow.port);
        tokio::spawn(async move { one(&c1, url).await })
    };
    // The slow body is half written when the second download runs from start to end.
    while slow.heads.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let second = one(&c2, format!("http://127.0.0.1:{}/p", fast.port))
        .await
        .unwrap();
    gate.notify_one();
    let first = first.await.unwrap().unwrap();
    let a_body = [a_head, a_tail].concat();
    for (f, body) in [(&first, &a_body), (&second, &b_body)] {
        let path = f.saved.as_ref().unwrap();
        assert_eq!(path, &dir.join(hex(&Sha1::digest(body))));
        assert_eq!(&std::fs::read(path).unwrap(), body);
    }
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "no temp file left: {names:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pack given up while it downloads: its connection closes at once and the batch goes on
/// with the next pack, whose result is the only one reported.
#[tokio::test]
async fn a_cancelled_pack_stops_its_download() {
    let hang = serve(Reply::Hang).await;
    let ok = serve(Reply::Body {
        body: b"pack".to_vec(),
        len: true,
    })
    .await;
    let c = ctx(local());
    let mut b = Batch::new(vec![
        job(1, format!("http://127.0.0.1:{}/p", hang.port)),
        job(2, format!("http://127.0.0.1:{}/p", ok.port)),
    ]);
    // The first pack is requested and waits (the driver drops `run` between wakes).
    tokio::select! {
        _ = b.run(&c) => panic!("the hanging pack ended"),
        () = tokio::time::sleep(Duration::from_millis(200)) => {}
    }
    assert_eq!(hang.heads.lock().unwrap().len(), 1);
    let closed = hang.closed.notified();
    b.cancel(&[1]);
    tokio::time::timeout(Duration::from_secs(5), closed)
        .await
        .expect("the cancelled download's connection closes");
    let r = tokio::time::timeout(Duration::from_secs(5), b.run(&c))
        .await
        .expect("the next pack runs");
    assert_eq!(r.batch, [2]);
    assert_eq!(r.results.len(), 1);
    assert_eq!(r.results[0].0, 2);
    assert!(r.results[0].1.is_ok());
    // Cancelling everything leaves nothing to run.
    let mut b = Batch::new(vec![job(3, String::new())]);
    b.cancel(&[3]);
    assert!(b.is_spent());
}

/// The 26.x order drawn from the JVM salt: two salts give the two captured runs, and every
/// salt gives a rotation of the map's slot order (12 orders in all).
#[test]
fn the_26_x_header_order_follows_the_salt() {
    let names = |salt| -> Vec<&'static str> {
        headers_drawn(GameVersion::V26_4, "Packs", uuid::Uuid::nil(), salt)
            .into_iter()
            .map(|h| h.0)
            .collect()
    };
    let captured = |capture: &str| -> Vec<String> {
        capture
            .split("\r\n")
            .skip(1)
            .take(6)
            .map(|l| l.split(':').next().unwrap().to_owned())
            .collect()
    };
    // Odd salt, start slot 11: downwards; even salt 0, start slot 0: upwards.
    assert_eq!(names(0xFFFF_FFFF), captured(CAPTURE_26_4[0]));
    assert_eq!(names(0), captured(CAPTURE_26_4[1]));
    let mut seen = std::collections::HashSet::new();
    for i in 0..4096u32 {
        seen.insert(names(i.wrapping_mul(0x9E37_79B9)));
    }
    assert_eq!(seen.len(), 12, "{seen:?}");
    // The values do not depend on the order.
    let h = headers_drawn(GameVersion::V26_1, "Packs", uuid::Uuid::nil(), 7);
    assert!(h.contains(&("X-Minecraft-Pack-Format", "84.0".to_owned())));
    assert!(h.contains(&("User-Agent", "Minecraft Java/26.1".to_owned())));
}

/// The request heads `HttpURLConnection` sent for a pack download with one redirect hop
/// (`{hop}` / `{end}` = the two servers' ports), captured from the real JDK calls the client
/// makes (`url.openConnection(proxy)`, the header map's entries set in iteration order,
/// `getInputStream`). 1.8.9 / 1.12.2: a `HashMap` of three headers on Java 8 (captured on
/// 8u492; the game's runtime is 8u51, hence its `User-Agent`).
const CAPTURE_1_8_9: [&str; 2] = [
    "GET /pack.zip HTTP/1.1\r\n\
     X-Minecraft-Version: 1.8.9\r\n\
     X-Minecraft-Username: Packs\r\n\
     X-Minecraft-UUID: 00000000000000000000000000000000\r\n\
     User-Agent: Java/1.8.0_492\r\n\
     Host: 127.0.0.1:{hop}\r\n\
     Accept: text/html, image/gif, image/jpeg, *; q=.2, */*; q=.2\r\n\
     Connection: keep-alive\r\n\r\n",
    "GET /end.zip?x=1 HTTP/1.1\r\n\
     X-Minecraft-Version: 1.8.9\r\n\
     X-Minecraft-Username: Packs\r\n\
     X-Minecraft-UUID: 00000000000000000000000000000000\r\n\
     User-Agent: Java/1.8.0_492\r\n\
     Host: 127.0.0.1:{end}\r\n\
     Accept: text/html, image/gif, image/jpeg, *; q=.2, */*; q=.2\r\n\
     Connection: keep-alive\r\n\r\n",
];

/// 1.16.5: a `HashMap` of six headers on Java 8.
const CAPTURE_1_16_5: [&str; 2] = [
    "GET /pack.zip HTTP/1.1\r\n\
     X-Minecraft-Version: 1.16.5\r\n\
     X-Minecraft-Version-ID: 1.16.5\r\n\
     X-Minecraft-Username: Packs\r\n\
     X-Minecraft-Pack-Format: 6\r\n\
     User-Agent: Minecraft Java/1.16.5\r\n\
     X-Minecraft-UUID: 00000000000000000000000000000000\r\n\
     Host: 127.0.0.1:{hop}\r\n\
     Accept: text/html, image/gif, image/jpeg, *; q=.2, */*; q=.2\r\n\
     Connection: keep-alive\r\n\r\n",
    "GET /end.zip?x=1 HTTP/1.1\r\n\
     X-Minecraft-Version: 1.16.5\r\n\
     X-Minecraft-Version-ID: 1.16.5\r\n\
     X-Minecraft-Username: Packs\r\n\
     X-Minecraft-Pack-Format: 6\r\n\
     User-Agent: Minecraft Java/1.16.5\r\n\
     X-Minecraft-UUID: 00000000000000000000000000000000\r\n\
     Host: 127.0.0.1:{end}\r\n\
     Accept: text/html, image/gif, image/jpeg, *; q=.2, */*; q=.2\r\n\
     Connection: keep-alive\r\n\r\n",
];

/// 26.4 on Java 25: `Map.of` of six headers, whose iteration order is drawn once per JVM start.
/// Two captured runs (of six); every run was one of these rotations, forwards or backwards, of
/// the map's slot order.
const CAPTURE_26_4: [&str; 2] = [
    "GET /pack.zip HTTP/1.1\r\n\
     X-Minecraft-Pack-Format: 104.0\r\n\
     X-Minecraft-Version-ID: 26.4\r\n\
     X-Minecraft-UUID: 00000000000000000000000000000000\r\n\
     X-Minecraft-Username: Packs\r\n\
     User-Agent: Minecraft Java/26.4\r\n\
     X-Minecraft-Version: 26.4\r\n\
     Host: 127.0.0.1:{hop}\r\n\
     Accept: */*\r\n\
     Connection: keep-alive\r\n\r\n",
    "GET /pack.zip HTTP/1.1\r\n\
     X-Minecraft-Username: Packs\r\n\
     X-Minecraft-UUID: 00000000000000000000000000000000\r\n\
     X-Minecraft-Version-ID: 26.4\r\n\
     X-Minecraft-Pack-Format: 104.0\r\n\
     X-Minecraft-Version: 26.4\r\n\
     User-Agent: Minecraft Java/26.4\r\n\
     Host: 127.0.0.1:{hop}\r\n\
     Accept: */*\r\n\
     Connection: keep-alive\r\n\r\n",
];

/// The 26.x map's slot order (the cycle every run's order is a rotation of).
const SLOTS_26: [&str; 6] = [
    "User-Agent",
    "X-Minecraft-Username",
    "X-Minecraft-UUID",
    "X-Minecraft-Version-ID",
    "X-Minecraft-Pack-Format",
    "X-Minecraft-Version",
];

/// Downloads through one redirect hop with `v`'s headers; returns both request heads and the
/// two ports.
async fn heads_through_a_hop(v: GameVersion) -> ([String; 2], u16, u16) {
    heads_through_a_hop_with(v, local()).await
}

/// [`heads_through_a_hop`] with `config`.
async fn heads_through_a_hop_with(v: GameVersion, config: PackDownload) -> ([String; 2], u16, u16) {
    let end = serve(Reply::Body {
        body: b"pack".to_vec(),
        len: true,
    })
    .await;
    let hop = serve(Reply::Redirect(format!(
        "http://127.0.0.1:{}/end.zip?x=1",
        end.port
    )))
    .await;
    let c = ctx_for(v, config, Connector::new());
    one(&c, format!("http://127.0.0.1:{}/pack.zip", hop.port))
        .await
        .unwrap();
    let first = hop.heads.lock().unwrap().clone();
    let second = end.heads.lock().unwrap().clone();
    assert_eq!((first.len(), second.len()), (1, 1));
    ([first[0].clone(), second[0].clone()], hop.port, end.port)
}

fn expected(capture: &str, hop: u16, end: u16) -> String {
    capture
        .replace("{hop}", &hop.to_string())
        .replace("{end}", &end.to_string())
        .replace("Java/1.8.0_492", "Java/1.8.0_51")
}

#[tokio::test]
async fn the_request_head_is_the_real_clients_on_java_8() {
    for (v, capture) in [
        (GameVersion::V1_8_9, CAPTURE_1_8_9),
        (GameVersion::V1_16_5, CAPTURE_1_16_5),
    ] {
        let (heads, hop, end) = heads_through_a_hop(v).await;
        for (got, want) in heads.iter().zip(capture) {
            assert_eq!(got, &expected(want, hop, end), "{v:?}");
        }
    }
    // 1.12.2 sends 1.8.9's head with its own version.
    let (heads, hop, end) = heads_through_a_hop(GameVersion::V1_12_2).await;
    assert_eq!(
        heads[0],
        expected(CAPTURE_1_8_9[0], hop, end).replace("1.8.9", "1.12.2")
    );
}

/// The default Java 8 line is the official launcher's `jre-legacy` on Windows x64 (8u51, what
/// `expected` puts into the captures); a custom version replaces exactly that line on every
/// hop, byte for byte, on 1.8.9 and 1.12.2 (the versions that set no `User-Agent`).
#[tokio::test]
async fn the_java_8_agent_line_is_settable() {
    let custom = || local().java8_version("1.8.0_202").unwrap();
    let (heads, hop, end) = heads_through_a_hop_with(GameVersion::V1_8_9, custom()).await;
    for (got, want) in heads.iter().zip(CAPTURE_1_8_9) {
        let want = expected(want, hop, end);
        assert!(want.contains("\r\nUser-Agent: Java/1.8.0_51\r\n"));
        assert_eq!(got, &want.replace("Java/1.8.0_51", "Java/1.8.0_202"));
    }
    let (heads, hop, end) = heads_through_a_hop_with(GameVersion::V1_12_2, custom()).await;
    assert_eq!(
        heads[0],
        expected(CAPTURE_1_8_9[0], hop, end)
            .replace("1.8.9", "1.12.2")
            .replace("Java/1.8.0_51", "Java/1.8.0_202")
    );
}

/// 1.16.5 sets `User-Agent: Minecraft Java/1.16.5` itself: the Java 8 setting changes nothing
/// there, its head stays the capture's byte for byte.
#[tokio::test]
async fn the_java_8_version_leaves_1_16_5_alone() {
    let (heads, hop, end) = heads_through_a_hop_with(
        GameVersion::V1_16_5,
        local().java8_version("1.8.0_202").unwrap(),
    )
    .await;
    for (got, want) in heads.iter().zip(CAPTURE_1_16_5) {
        assert_eq!(got, &expected(want, hop, end));
    }
}

/// 26.x sets its own `User-Agent`: the Java 8 setting changes nothing there.
#[tokio::test]
async fn the_java_8_version_leaves_26_x_alone() {
    let (heads, _, _) = heads_through_a_hop_with(
        GameVersion::V26_4,
        local().java8_version("1.8.0_202").unwrap(),
    )
    .await;
    for h in &heads {
        assert!(h.contains("\r\nUser-Agent: Minecraft Java/26.4\r\n"), "{h}");
        assert!(!h.contains("1.8.0"), "{h}");
        assert_eq!(h.matches("User-Agent").count(), 1, "{h}");
    }
}

#[test]
fn java_8_versions_are_validated() {
    use crate::packs::JavaVersionError;
    for (bad, err) in [
        ("", JavaVersionError::Empty),
        (
            "1.8.0_51\r\nX-Injected: 1",
            JavaVersionError::ControlCharacter,
        ),
        ("1.8.0_51\n", JavaVersionError::ControlCharacter),
        ("1.8.0\t51", JavaVersionError::ControlCharacter),
        ("1.8.0_51\0", JavaVersionError::ControlCharacter),
        ("1.8.0_51\u{7f}", JavaVersionError::ControlCharacter),
        ("1.8.0_51\u{85}", JavaVersionError::ControlCharacter),
    ] {
        assert_eq!(PackDownload::new().java8_version(bad), Err(err), "{bad:?}");
    }
    for good in ["1.8.0_51", "1.8.0_202", "1.8.0_74"] {
        let d = PackDownload::new().java8_version(good).unwrap();
        assert_ne!(d, PackDownload::new());
    }
}

/// 26.4: everything but the order of the six game headers is fixed; that order is one of the
/// map's rotations and the same on both hops.
#[tokio::test]
async fn the_request_head_is_the_real_clients_on_26_4() {
    let (heads, hop, end) = heads_through_a_hop(GameVersion::V26_4).await;
    let lines: Vec<Vec<&str>> = heads.iter().map(|h| h.split("\r\n").collect()).collect();
    assert_eq!(lines[0][1..7], lines[1][1..7], "same order on both hops");
    let names: Vec<&str> = lines[0][1..7]
        .iter()
        .map(|l| l.split(':').next().unwrap())
        .collect();
    let rotations: Vec<Vec<&str>> = (0..6)
        .flat_map(|i| {
            let fwd: Vec<&str> = (0..6).map(|k| SLOTS_26[(i + k) % 6]).collect();
            let back: Vec<&str> = (0..6).map(|k| SLOTS_26[(i + 6 - k) % 6]).collect();
            [fwd, back]
        })
        .collect();
    assert!(rotations.contains(&names), "{names:?}");
    // The rest, byte for byte: the capture with its header lines in this run's order.
    for (got, (port, path)) in heads
        .iter()
        .zip([(hop, "/pack.zip"), (end, "/end.zip?x=1")])
    {
        let capture = CAPTURE_26_4[0].replace("/pack.zip", path);
        let mut want: Vec<String> = capture.split("\r\n").map(str::to_owned).collect();
        let by_name = |n: &str| {
            capture
                .split("\r\n")
                .find(|l| l.starts_with(&format!("{n}:")))
                .unwrap()
                .to_owned()
        };
        for (i, n) in names.iter().enumerate() {
            want[1 + i] = by_name(n);
        }
        let want = want.join("\r\n").replace("{hop}", &port.to_string());
        assert_eq!(got, &want);
    }
}

/// 26.4.1 sends 26.4's head with its own version name; the pack format is the same.
#[test]
fn the_headers_of_26_4_1_name_26_4_1() {
    let headers = |v| headers_drawn(v, "Packs", uuid::Uuid::nil(), 7);
    let named = |v: String| v.replace("26.4", "26.4.1");
    let of_26_4 = headers(GameVersion::V26_4).into_iter();
    let want: Vec<_> = of_26_4.map(|(k, v)| (k, named(v))).collect();
    let got = headers(GameVersion::V26_4_1);
    assert_eq!(got, want);
    for (key, value) in [
        ("X-Minecraft-Version", "26.4.1"),
        ("X-Minecraft-Version-ID", "26.4.1"),
        ("X-Minecraft-Pack-Format", "104.0"),
        ("User-Agent", "Minecraft Java/26.4.1"),
    ] {
        assert!(got.contains(&(key, value.to_owned())), "{key}: {got:?}");
    }
}

/// DNS rebinding: a public-looking name that resolves to a local address is refused on a
/// direct route (any local address among the answers), before a connection; with
/// `allow_local` the download connects to the address the check saw.
#[tokio::test]
async fn a_name_resolving_to_a_local_address_is_refused() {
    let s = serve(Reply::Body {
        body: b"pack".to_vec(),
        len: true,
    })
    .await;
    let public: std::net::IpAddr = "203.0.113.7".parse().unwrap();
    let loopback: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    let resolver = Arc::new(FakeResolver {
        table: vec![
            ("packs.test", vec![loopback]),
            ("mixed.test", vec![public, loopback]),
        ],
        ..FakeResolver::default()
    });
    let connector = Connector::new().with_resolver(resolver.clone());
    let strict = ctx_with(PackDownload::new(), connector.clone());
    for host in ["packs.test", "mixed.test"] {
        let e = one(&strict, format!("http://{host}:{}/p", s.port))
            .await
            .unwrap_err();
        assert!(e.contains("local host"), "{host}: {e}");
    }
    assert!(s.heads.lock().unwrap().is_empty());
    assert_eq!(
        *resolver.asked.lock().unwrap(),
        ["packs.test", "mixed.test"]
    );
    let f = one(
        &ctx_with(local(), connector),
        format!("http://packs.test:{}/p", s.port),
    )
    .await
    .unwrap();
    assert_eq!(f.size, 4);
    assert_eq!(s.heads.lock().unwrap().len(), 1);
}

/// A proxied route never resolves the pack's host itself: the proxy gets the name.
#[tokio::test]
async fn a_proxied_route_leaves_the_name_to_the_proxy() {
    let s = serve(Reply::Body {
        body: b"pack".to_vec(),
        len: true,
    })
    .await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let proxy = socks_logging(s.port, seen.clone()).await;
    let resolver = Arc::new(FakeResolver::default());
    let via = Connector::new()
        .with_resolver(resolver.clone())
        .with_proxy(Socks5Proxy::new(proxy))
        .with_policy(ProxyPolicy::custom(|_| Route::Proxy));
    let f = one(
        &ctx_with(PackDownload::new(), via),
        format!("http://packs.test:{}/p", s.port),
    )
    .await
    .unwrap();
    assert_eq!(f.size, 4);
    assert!(resolver.asked.lock().unwrap().is_empty());
    assert_eq!(*seen.lock().unwrap(), ["packs.test"]);
    assert!(s.heads.lock().unwrap()[0].contains(&format!("\r\nHost: packs.test:{}\r\n", s.port)));
}
