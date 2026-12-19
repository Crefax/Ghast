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
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = TargetAddr::from(l.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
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
                s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                let mut up = TcpStream::connect(("127.0.0.1", to)).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
            });
        }
    });
    addr
}

fn ctx_with(config: PackDownload, connector: Connector) -> Arc<DownloadCtx> {
    let v = GameVersion::V26_1;
    Arc::new(DownloadCtx::new(
        config,
        connector,
        v,
        headers(v, "Packs", uuid::Uuid::nil()),
    ))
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
    r.results.pop().unwrap().1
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

#[test]
fn the_http_client_is_built_once_per_route() {
    let c = ctx(local());
    c.client(false).unwrap();
    c.client(false).unwrap();
    assert!(c.clients.lock().unwrap()[0].is_some());
    assert!(c.clients.lock().unwrap()[1].is_none());
    // Through the proxy with none set: an error, nothing kept.
    assert!(c.client(true).is_err());
    assert!(c.clients.lock().unwrap()[1].is_none());
}

#[test]
fn accept_header_per_version() {
    let accept = |v| {
        headers(v, "a", uuid::Uuid::nil())
            .into_iter()
            .find(|h| h.0 == "Accept")
            .unwrap()
            .1
    };
    for v in [
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
    ] {
        assert!(accept(v).starts_with("text/html"), "{v:?}");
    }
    for v in [GameVersion::V26_1, GameVersion::V26_4] {
        assert_eq!(accept(v), "*/*", "{v:?}");
    }
}
