//! HTTP + WebSocket server of a viewer.
//!
//! ```text
//! GET /                 the page (?mode=fp first person | tp third person | free; ?replay=<name>)
//! GET /status           {running, port, viewers, inGame, account}
//! GET /v2/<file>        script, worker, block data and texture pack (content-hashed names)
//! GET /skins/<sha>.png  player skins and capes the feed downloaded
//! GET /replays          the recordings as JSON, newest first
//! WS  /ws               the live stream; ?replay=<name>&t=<ms>&speed=<x>: a recording instead
//! ```
//!
//! With a token every request must carry it. Without one, requests of other web sites are refused
//! (`own_page`).
//!
//! The page may only send clock pings, flow-control ACKs and (on a recording) playback
//! controls; nothing reaches the Minecraft connection.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::sync::{mpsc, watch};

use crate::Viewer;
use crate::assets::Assets;
use crate::protocol::{Reader, Writer, c, s};
use crate::replay::{ReplayCmd, ReplayStream};
use crate::skins::SkinStore;
use crate::stream::{DEFAULT_WINDOW, Out};

/// The running server of a viewer.
#[derive(Default)]
pub(crate) struct Control {
    state: Mutex<ControlState>,
    replays: AtomicUsize,
    start_lock: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct ControlState {
    addr: Option<SocketAddr>,
    shutdown: Option<Arc<watch::Sender<bool>>>,
    done: Option<tokio::task::JoinHandle<()>>,
}

impl Control {
    fn lock(&self) -> std::sync::MutexGuard<'_, ControlState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn port(&self) -> Option<u16> {
        self.lock().addr.map(|a| a.port())
    }

    pub(crate) fn replays(&self) -> usize {
        self.replays.load(Ordering::Relaxed)
    }

    pub(crate) async fn stop(&self) {
        let (n, done) = {
            let mut g = self.lock();
            g.addr = None;
            (g.shutdown.take(), g.done.take())
        };
        if let Some(n) = n {
            n.send_replace(true);
        }
        if let Some(d) = done {
            let _ = d.await;
        }
    }
}

static ASSETS: Mutex<Option<Arc<Assets>>> = Mutex::new(None);

async fn assets(v: &Viewer) -> std::io::Result<Arc<Assets>> {
    if let Some(a) = ASSETS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    {
        return Ok(a);
    }
    let (cfg, proxy) = (v.config().clone(), v.download_proxy().cloned());
    let a = tokio::task::spawn_blocking(move || {
        Assets::load_via(&cfg.cache_dir, cfg.client_jar.as_deref(), proxy.as_ref())
    })
    .await
    .map_err(std::io::Error::other)??;
    let a = Arc::new(a);
    *ASSETS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::clone(&a));
    Ok(a)
}

#[derive(Clone)]
struct App {
    viewer: Viewer,
    assets: Arc<Assets>,
    quit: Quit,
}

/// The shutdown signal of the server's tasks. It stays raised (unlike a `Notify`, which only
/// wakes the tasks waiting at that moment), so a task that is busy or just starting sees it too.
#[derive(Clone)]
struct Quit(watch::Receiver<bool>);

impl Quit {
    async fn raised(&mut self) {
        // an error: the sender is gone, and the server with it
        let _ = self.0.wait_for(|q| *q).await;
    }
}

pub(crate) async fn start(v: &Viewer) -> std::io::Result<SocketAddr> {
    let ctl = v.control();
    let _guard = ctl.start_lock.lock().await;
    if let Some(a) = ctl.lock().addr {
        return Ok(a);
    }
    let assets = assets(v).await?;
    let cfg = v.config();
    let listener = tokio::net::TcpListener::bind((cfg.host, cfg.port)).await?;
    let addr = listener.local_addr()?;
    let (stop, quit) = watch::channel(false);
    let (stop, quit) = (Arc::new(stop), Quit(quit));
    let app = App {
        viewer: v.clone(),
        assets,
        quit: quit.clone(),
    };
    let router = router(app);
    let mut q = quit.clone();
    let server = tokio::spawn(async move {
        let r = axum::serve(listener, router)
            .with_graceful_shutdown(async move { q.raised().await })
            .await;
        if let Err(e) = r {
            log::warn!("[viewer] server: {e}");
        }
    });
    // the idle stop: no page for `idle`
    let weak = Arc::downgrade(&v.inner);
    let idle = cfg.idle;
    let mut quit = quit;
    let raise = Arc::clone(&stop);
    let done = tokio::spawn(async move {
        let mut quiet = Duration::ZERO;
        let step = Duration::from_millis(500);
        loop {
            tokio::select! {
                () = tokio::time::sleep(step) => {}
                () = quit.raised() => break,
            }
            let Some(inner) = weak.upgrade() else { break };
            let v = Viewer { inner };
            if v.status().viewers > 0 {
                quiet = Duration::ZERO;
                continue;
            }
            quiet += step;
            if quiet >= idle {
                log::info!("[viewer] stopped (nobody watching)");
                let mut g = v.control().lock();
                g.addr = None;
                g.shutdown = None;
                g.done = None;
                break;
            }
        }
        raise.send_replace(true);
        let _ = server.await;
    });
    {
        let mut g = ctl.lock();
        g.addr = Some(addr);
        g.shutdown = Some(stop);
        g.done = Some(done);
    }
    log::info!(
        "[viewer] on http://{addr}/ (view {} chunks)",
        cfg.view_distance
    );
    Ok(addr)
}

fn router(app: App) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/index.html", get(index))
        .route("/status", get(status))
        .route("/replays", get(replays))
        .route("/v2/{file}", get(v2))
        .route("/skins/{file}", get(skin))
        .route("/ws", get(ws))
        .fallback(|| async { plain(StatusCode::NOT_FOUND, "not found") })
        .with_state(app)
}

// ---- access ------------------------------------------------------------------------------------

const COOKIE: &str = "ghast_viewer_token";

/// Whether the request may be answered. With a token: it carries the token (`true`: as a query
/// parameter, so the page gets the cookie). Without one: [`own_page`].
#[allow(clippy::result_large_err)]
fn authorized(
    app: &App,
    headers: &HeaderMap,
    query: &HashMap<String, String>,
) -> Result<bool, Response> {
    let Some(token) = app.viewer.config().token.as_deref() else {
        // an unreadable header is an empty one, which `own_page` refuses
        let text = |name| headers.get(name).map(|h| h.to_str().unwrap_or(""));
        return if own_page(text(header::HOST), text(header::ORIGIN)) {
            Ok(false)
        } else {
            Err(plain(
                StatusCode::FORBIDDEN,
                "refused: without a token, open the viewer by its IP address or as localhost",
            ))
        };
    };
    let eq = |a: &str| constant_eq(a.as_bytes(), token.as_bytes());
    if let Some(t) = query.get("token")
        && eq(t)
    {
        return Ok(true);
    }
    if let Some(h) = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        && h.strip_prefix("Bearer ").is_some_and(eq)
    {
        return Ok(false);
    }
    for c in headers.get_all(header::COOKIE) {
        let Ok(c) = c.to_str() else { continue };
        for part in c.split(';') {
            if let Some(v) = part
                .trim()
                .strip_prefix(COOKIE)
                .and_then(|r| r.strip_prefix('='))
                && eq(v)
            {
                return Ok(false);
            }
        }
    }
    Err(plain(StatusCode::UNAUTHORIZED, "token required"))
}

/// Whether a request to a server without a token comes from the viewer's own page or from a
/// native client, not from another web site open in the user's browser (a browser lets any page
/// connect to `ws://127.0.0.1:<port>/ws`):
///
/// - `Host` must be an IP address or `localhost`. A site that points its own DNS name at this
///   machine (DNS rebinding) has the same origin as the server, but its name in `Host`.
/// - `Origin`, when there is one (browsers send it with every WebSocket), must be the server's.
fn own_page(host: Option<&str>, origin: Option<&str>) -> bool {
    let Some(host) = host else {
        return origin.is_none(); // no browser: they always send Host
    };
    let Ok(at) = host.parse::<Authority>() else {
        return false;
    };
    let name = at.host();
    let ip = name
        .strip_prefix('[')
        .and_then(|n| n.strip_suffix(']'))
        .unwrap_or(name);
    if !name.eq_ignore_ascii_case("localhost") && ip.parse::<IpAddr>().is_err() {
        return false;
    }
    origin.is_none_or(|o| {
        o.strip_prefix("http://")
            .or_else(|| o.strip_prefix("https://"))
            .is_some_and(|o| o.eq_ignore_ascii_case(host))
    })
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn plain(code: StatusCode, text: &'static str) -> Response {
    (
        code,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        text,
    )
        .into_response()
}

fn no_store(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    r
}

// ---- routes ------------------------------------------------------------------------------------

async fn index(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let set_cookie = match authorized(&app, &headers, &q) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let mut r = no_store(
        (
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            app.assets.page().to_string(),
        )
            .into_response(),
    );
    if set_cookie
        && let Some(t) = &app.viewer.config().token
        && let Ok(v) =
            HeaderValue::from_str(&format!("{COOKIE}={t}; Path=/; HttpOnly; SameSite=Strict"))
    {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
    r
}

async fn status(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = authorized(&app, &headers, &q) {
        return r;
    }
    let st = app.viewer.status();
    let body = serde_json::json!({
        "running": st.running, "port": st.port, "viewers": st.viewers, "inGame": st.in_game,
        "account": app.viewer.config().account,
    });
    no_store(
        (
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            body.to_string(),
        )
            .into_response(),
    )
}

async fn replays(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = authorized(&app, &headers, &q) {
        return r;
    }
    let list = match &app.viewer.config().replay_dir {
        Some(d) => {
            let d = d.clone();
            tokio::task::spawn_blocking(move || crate::record::list_recordings(&d))
                .await
                .unwrap_or_default()
        }
        None => Vec::new(),
    };
    let out: Vec<serde_json::Value> = list
        .iter()
        .map(|m| {
            let mut j = serde_json::json!({ "name": m.name, "start": m.start, "end": m.end, "bytes": m.bytes });
            if let Some(n) = &m.note {
                j["note"] = serde_json::Value::String(n.clone());
            }
            j
        })
        .collect();
    no_store(
        (
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            serde_json::Value::Array(out).to_string(),
        )
            .into_response(),
    )
}

async fn v2(
    State(app): State<App>,
    Path(file): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = authorized(&app, &headers, &q) {
        return r;
    }
    let Some(a) = app.assets.get(&file) else {
        return plain(StatusCode::NOT_FOUND, "not found");
    };
    let gz_ok = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| h.split(',').any(|p| p.trim().starts_with("gzip")));
    let (body, gz) = match (&a.gzip, gz_ok) {
        (Some(g), true) => (g.clone(), true),
        _ => (a.body.clone(), false),
    };
    let mut r = Response::new(Body::from(body));
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(a.content_type),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=604800, immutable"),
    );
    h.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if gz {
        h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    r
}

async fn skin(
    State(app): State<App>,
    Path(file): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = authorized(&app, &headers, &q) {
        return r;
    }
    let Some(png) = SkinStore::global().file(&format!("skins/{file}")) else {
        return plain(StatusCode::NOT_FOUND, "not found");
    };
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=604800, immutable"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Bytes::copy_from_slice(&png),
    )
        .into_response()
}

async fn ws(
    State(app): State<App>,
    upgrade: WebSocketUpgrade,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = authorized(&app, &headers, &q) {
        return r;
    }
    let mode = q.get("mode").cloned().unwrap_or_else(|| "fp".into());
    let upgrade = upgrade.max_message_size(1024).max_frame_size(1024);
    if let Some(name) = q.get("replay").cloned() {
        let from = q
            .get("t")
            .and_then(|t| t.parse::<f64>().ok())
            .unwrap_or(0.0);
        let speed = q
            .get("speed")
            .and_then(|t| t.parse::<f64>().ok())
            .unwrap_or(1.0);
        return upgrade.on_upgrade(move |sock| replay_socket(app, sock, name, mode, from, speed));
    }
    upgrade.on_upgrade(move |sock| live_socket(app, sock, mode))
}

// ---- sockets -----------------------------------------------------------------------------------

/// A page nothing was heard of for this long is gone. A page pings every second, in a background
/// tab about once a minute, and any browser answers [`ASK_AFTER`]'s ping by itself.
const GONE_AFTER: Duration = Duration::from_secs(150);
/// A silent page is asked for a sign of life this often.
const ASK_AFTER: Duration = Duration::from_secs(50);
/// How long a page that is left may take for what is queued (the close message at its end).
const LAST_WORDS: Duration = Duration::from_secs(5);

enum WsCmd {
    Frame(Bytes),
    /// A WebSocket ping: the browser answers it, the page's script never sees it.
    Ask,
    Close(u16, &'static str),
    Terminate,
}

/// What the two tasks of a page socket and its [`WsOut`] share.
struct Link {
    /// Bytes given to the writer and not written yet.
    queued: AtomicUsize,
    /// Lowered once, by whoever finds the page gone or too slow.
    open: watch::Sender<bool>,
}

impl Link {
    fn is_open(&self) -> bool {
        *self.open.borrow()
    }
    fn close(&self) {
        self.open.send_replace(false);
    }
}

/// A page socket as a stream output: frames go to the writer task, which counts what is queued.
#[derive(Clone)]
struct WsOut {
    tx: mpsc::UnboundedSender<WsCmd>,
    link: Arc<Link>,
}

impl Out for WsOut {
    fn send(&mut self, frame: Bytes) -> bool {
        if !self.link.is_open() {
            return false;
        }
        self.link.queued.fetch_add(frame.len(), Ordering::Relaxed);
        self.tx.send(WsCmd::Frame(frame)).is_ok()
    }
    fn buffered(&self) -> usize {
        self.link.queued.load(Ordering::Relaxed)
    }
    fn is_open(&self) -> bool {
        self.link.is_open()
    }
    fn terminate(&mut self) {
        self.link.close();
        let _ = self.tx.send(WsCmd::Terminate);
    }
}

/// The server's end of a page socket: what the page sends, and the writer task.
struct PageSocket {
    stream: futures_util::stream::SplitStream<WebSocket>,
    tx: mpsc::UnboundedSender<WsCmd>,
    link: Arc<Link>,
    closed: watch::Receiver<bool>,
    write: tokio::task::JoinHandle<()>,
}

impl PageSocket {
    fn new(sock: WebSocket) -> (Self, WsOut) {
        let (sink, stream) = sock.split();
        let (tx, rx) = mpsc::unbounded_channel();
        let (open, closed) = watch::channel(true);
        let link = Arc::new(Link {
            queued: AtomicUsize::new(0),
            open,
        });
        let out = WsOut {
            tx: tx.clone(),
            link: Arc::clone(&link),
        };
        let page = PageSocket {
            stream,
            tx,
            write: tokio::spawn(writer(sink, rx, Arc::clone(&link))),
            link,
            closed,
        };
        (page, out)
    }

    /// The next message of the page; `None` once it left, is gone or was cut off.
    async fn next(&mut self) -> Option<Message> {
        let mut silent = Duration::ZERO;
        loop {
            tokio::select! {
                m = self.stream.next() => return m?.ok(),
                _ = self.closed.wait_for(|open| !*open) => return None,
                () = tokio::time::sleep(ASK_AFTER) => {
                    silent += ASK_AFTER;
                    if silent >= GONE_AFTER {
                        log::info!("[viewer] page gone without a word, closing");
                        return None;
                    }
                    let _ = self.tx.send(WsCmd::Ask);
                }
            }
        }
    }

    fn close(&self, code: u16, reason: &'static str) {
        let _ = self.tx.send(WsCmd::Close(code, reason));
    }

    /// Ends the socket: what is queued still goes out, but nobody waits for a page that does not
    /// take it.
    async fn leave(mut self) {
        self.link.close();
        let _ = self.tx.send(WsCmd::Terminate);
        if tokio::time::timeout(LAST_WORDS, &mut self.write)
            .await
            .is_err()
        {
            self.write.abort();
        }
    }
}

/// Writes queued frames to the socket until closed.
async fn writer(
    mut sink: futures_util::stream::SplitSink<WebSocket, Message>,
    mut rx: mpsc::UnboundedReceiver<WsCmd>,
    link: Arc<Link>,
) {
    while let Some(cmd) = rx.recv().await {
        let (msg, n) = match cmd {
            WsCmd::Frame(b) => {
                let n = b.len();
                (Message::Binary(b), n)
            }
            WsCmd::Ask => (Message::Ping(Bytes::new()), 0),
            WsCmd::Close(code, reason) => {
                let _ = sink
                    .send(Message::Close(Some(CloseFrame {
                        code,
                        reason: reason.into(),
                    })))
                    .await;
                break;
            }
            WsCmd::Terminate => break,
        };
        // a page that takes not even one frame in that time is gone, whatever it still sends
        let sent = tokio::time::timeout(GONE_AFTER, sink.send(msg)).await;
        link.queued.fetch_sub(n, Ordering::Relaxed);
        if !matches!(sent, Ok(Ok(()))) {
            break;
        }
    }
    link.close();
    let _ = tokio::time::timeout(LAST_WORDS, sink.close()).await;
}

fn pong(client: f64) -> Bytes {
    let mut w = Writer::with_capacity(24);
    let at = w.begin(s::PONG);
    w.f64(client).f64(crate::now_ms());
    w.end(at);
    Bytes::from(w.into_vec())
}

async fn live_socket(app: App, sock: WebSocket, mode: String) {
    let (mut page, mut pongs) = PageSocket::new(sock);
    let out = pongs.clone();
    let hub = Arc::clone(app.viewer.hub());
    let id = hub.add(Box::new(out), &mode, DEFAULT_WINDOW, true);
    log::info!(
        "[viewer] page connected ({} watching)",
        app.viewer.status().viewers
    );
    let mut quit = app.quit.clone();
    loop {
        let msg = tokio::select! {
            m = page.next() => m,
            () = quit.raised() => {
                page.close(1001, "server stopping");
                break;
            }
        };
        let Some(msg) = msg else { break };
        match msg {
            Message::Binary(b) => {
                if b.is_empty() || b.len() > 64 {
                    page.close(1003, "unexpected message");
                    break;
                }
                let mut r = Reader::new(&b);
                let ty = r.u8().unwrap_or(0);
                match (ty, r.f64()) {
                    (c::PING, Ok(t)) => {
                        pongs.send(pong(t));
                    }
                    (c::ACK, Ok(n)) => hub.ack(id, n),
                    _ => {
                        page.close(1003, "unexpected message");
                        break;
                    }
                }
            }
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) => {}
            Message::Text(_) => {
                page.close(1003, "unexpected message");
                break;
            }
        }
    }
    let bytes = hub.remove(id, true);
    page.leave().await;
    log::info!(
        "[viewer] page left ({} watching, {} KB sent)",
        app.viewer.status().viewers,
        bytes / 1024
    );
}

async fn replay_socket(
    app: App,
    sock: WebSocket,
    name: String,
    mode: String,
    from: f64,
    speed: f64,
) {
    let (mut page, out) = PageSocket::new(sock);
    let ctl = app.viewer.control();
    let meta = match &app.viewer.config().replay_dir {
        Some(dir) if crate::record::valid_recording_name(&name) => {
            let d = dir.clone();
            let n = name.clone();
            tokio::task::spawn_blocking(move || {
                crate::record::list_recordings(&d)
                    .into_iter()
                    .find(|m| m.name == n)
                    .map(|m| (m, d))
            })
            .await
            .ok()
            .flatten()
        }
        _ => None,
    };
    let Some((meta, dir)) = meta else {
        page.close(4004, "recording not found");
        page.leave().await;
        return;
    };
    ctl.replays.fetch_add(1, Ordering::Relaxed);
    log::info!("[viewer] replay {name} opened");
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<ReplayCmd>();
    let file = dir.join(format!("{name}.rec"));
    let player = ReplayStream::new(Box::new(out), meta, file, &mode, from, speed);
    let play = tokio::spawn(player.run(cmd_rx));
    let mut quit = app.quit.clone();
    loop {
        let msg = tokio::select! {
            m = page.next() => m,
            () = quit.raised() => break,
        };
        let Some(msg) = msg else { break };
        match msg {
            Message::Binary(b) => {
                if b.is_empty() || b.len() > 64 {
                    page.close(1003, "unexpected message");
                    break;
                }
                let mut r = Reader::new(&b);
                match r.u8().unwrap_or(0) {
                    c::PING => {
                        if let Ok(t) = r.f64() {
                            let _ = cmd_tx.send(ReplayCmd::Ping(t));
                        }
                    }
                    c::ACK => {}
                    c::REPLAY => {
                        if let (Ok(sp), Ok(seek)) = (r.f64(), r.f64()) {
                            let _ = cmd_tx.send(ReplayCmd::Control { speed: sp, seek });
                        }
                    }
                    _ => {
                        page.close(1003, "unexpected message");
                        break;
                    }
                }
            }
            Message::Close(_) => break,
            Message::Text(_) => {
                page.close(1003, "unexpected message");
                break;
            }
            _ => {}
        }
    }
    let _ = cmd_tx.send(ReplayCmd::Close);
    let bytes = play.await.unwrap_or(0);
    page.leave().await;
    ctl.replays.fetch_sub(1, Ordering::Relaxed);
    log::info!("[viewer] replay {name} closed ({} KB sent)", bytes / 1024);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ViewerConfig;
    use std::io::{Read as _, Write as _};

    /// A server without assets on a free loopback port, and its shutdown signal.
    async fn serve(token: Option<&str>) -> (SocketAddr, watch::Sender<bool>) {
        let mut cfg = ViewerConfig::new("Bot");
        cfg.token = token.map(str::to_string);
        serve_viewer(&Viewer::new_inline(cfg)).await
    }

    async fn serve_viewer(viewer: &Viewer) -> (SocketAddr, watch::Sender<bool>) {
        let (stop, quit) = watch::channel(false);
        let app = App {
            viewer: viewer.clone(),
            assets: Arc::new(Assets::from_parts(Vec::new(), Vec::new())),
            quit: Quit(quit),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(app)).await });
        (addr, stop)
    }

    /// The status code of `GET path` with these header lines.
    async fn get_code(addr: SocketAddr, path: &str, headers: &str) -> u16 {
        let req = format!("GET {path} HTTP/1.1\r\n{headers}\r\n");
        tokio::task::spawn_blocking(move || {
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut head = [0u8; 12]; // "HTTP/1.1 200"
            s.read_exact(&mut head).unwrap();
            std::str::from_utf8(&head[9..]).unwrap().parse().unwrap()
        })
        .await
        .unwrap()
    }

    const UPGRADE: &str = "Connection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";

    #[test]
    fn own_page_only() {
        let ok = |h: &str, o: Option<&str>| own_page(Some(h), o);
        // no Origin: a native client, or a browser opening the page
        for h in [
            "127.0.0.1:8090",
            "localhost:8090",
            "LocalHost",
            "[::1]:8090",
            "192.168.1.5:8090",
        ] {
            assert!(ok(h, None), "{h}");
            assert!(ok(h, Some(&format!("http://{h}"))), "{h}");
            assert!(ok(h, Some(&format!("https://{h}"))), "{h}");
            assert!(!ok(h, Some("http://evil.example")), "{h}");
            assert!(!ok(h, Some("null")), "{h}");
            assert!(!ok(h, Some("")), "{h}");
        }
        assert!(own_page(None, None));
        assert!(!own_page(None, Some("http://127.0.0.1:8090")));
        // another program's page on the same machine
        assert!(!ok("127.0.0.1:8090", Some("http://127.0.0.1:3000")));
        assert!(!ok(
            "127.0.0.1:8090",
            Some("http://127.0.0.1:8090.evil.example")
        ));
        assert!(!ok("127.0.0.1:8090", Some("ftp://127.0.0.1:8090")));
        // a DNS name pointed at this machine
        for h in [
            "evil.example:8090",
            "localhost.evil.example:8090",
            "127.0.0.1.evil.example",
            "",
            "a b",
        ] {
            assert!(!ok(h, None), "{h}");
            assert!(!ok(h, Some(&format!("http://{h}"))), "{h}");
        }
    }

    /// Without a token no web page of another site gets anything: not by its own name (`Origin`)
    /// and not by a DNS name it points at this machine (`Host`).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn other_sites_are_refused_without_a_token() {
        let (addr, _stop) = serve(None).await;
        let (evil, own) = ("http://evil.example", format!("http://{addr}"));
        let port = addr.port();
        for (path, host, origin, code) in [
            ("/ws", addr.to_string(), None, 101),
            ("/ws", addr.to_string(), Some(own.as_str()), 101),
            ("/ws", addr.to_string(), Some(evil), 403),
            ("/ws", format!("evil.example:{port}"), None, 403),
            ("/status", addr.to_string(), None, 200),
            ("/status", format!("localhost:{port}"), None, 200),
            ("/status", addr.to_string(), Some(evil), 403),
            ("/status", format!("evil.example:{port}"), None, 403),
            ("/", format!("evil.example:{port}"), None, 403),
            ("/replays", format!("evil.example:{port}"), None, 403),
        ] {
            let mut h = format!("Host: {host}\r\n");
            if let Some(o) = origin {
                h += &format!("Origin: {o}\r\n");
            }
            if path == "/ws" {
                h += UPGRADE;
            }
            assert_eq!(
                get_code(addr, path, &h).await,
                code,
                "{path} {host} {origin:?}"
            );
        }
    }

    /// With a token the token alone decides: a reverse proxy may rewrite `Host`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_token_decides_alone() {
        let (addr, _stop) = serve(Some("secret")).await;
        let proxied = "Host: bots.example\r\nOrigin: https://www.example\r\n";
        let bearer = format!("{proxied}Authorization: Bearer secret\r\n");
        assert_eq!(get_code(addr, "/status", &bearer).await, 200);
        assert_eq!(get_code(addr, "/ws", &(bearer + UPGRADE)).await, 101);
        assert_eq!(
            get_code(addr, "/status?token=secret", proxied).await,
            200,
            "query token"
        );
        assert_eq!(get_code(addr, "/status", proxied).await, 401);
        let local = format!("Host: {addr}\r\n");
        assert_eq!(get_code(addr, "/status", &local).await, 401);
    }

    /// A stop reaches a page whatever its task was doing at that moment.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_is_never_missed() {
        use tokio_tungstenite::tungstenite::Message as Msg;
        let (addr, stop) = serve(None).await;
        stop.send_replace(true);
        let (mut page, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
            .await
            .unwrap();
        let closed = async {
            while let Some(m) = page.next().await {
                if let Ok(Msg::Close(Some(f))) = m {
                    return u16::from(f.code);
                }
            }
            0
        };
        let code = tokio::time::timeout(Duration::from_secs(5), closed).await;
        assert_eq!(code, Ok(1001));
    }

    type PageSocket = tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >;

    /// A page on `viewer`'s live stream (the clock is paused: `pass` lets the sockets work).
    async fn watch_page(viewer: &Viewer, addr: SocketAddr) -> PageSocket {
        let (page, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
            .await
            .unwrap();
        while viewer.hub().streams() == 0 {
            pass(1).await;
        }
        page
    }

    /// Lets `secs` go by on the paused clock, in steps short enough for the sockets to keep up.
    async fn pass(secs: u32) {
        for _ in 0..secs * 10 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// A page that is gone without a word (a sleeping laptop, a lost Wi-Fi) stays for a while,
    /// not until TCP gives up.
    #[tokio::test(start_paused = true)]
    async fn a_silent_page_is_dropped() {
        let viewer = Viewer::new_inline(ViewerConfig::new("Bot"));
        let (addr, _stop) = serve_viewer(&viewer).await;
        let page = watch_page(&viewer, addr).await;
        // longer than a throttled background tab is silent
        pass(120).await;
        assert_eq!(viewer.hub().streams(), 1);
        pass(60).await;
        assert_eq!(viewer.hub().streams(), 0);
        assert_eq!(viewer.status().viewers, 0);
        drop(page);
    }

    /// A page that sends nothing of its own but is there (its browser answers) stays.
    #[tokio::test(start_paused = true)]
    async fn a_page_that_only_reads_stays() {
        let viewer = Viewer::new_inline(ViewerConfig::new("Bot"));
        let (addr, _stop) = serve_viewer(&viewer).await;
        let mut page = watch_page(&viewer, addr).await;
        let read = tokio::spawn(async move { while let Some(Ok(_)) = page.next().await {} });
        pass(600).await;
        assert_eq!(viewer.hub().streams(), 1);
        read.abort();
    }

    /// A page that takes nothing any more is cut off at the queue's limit, and its socket and its
    /// queue go with it.
    #[tokio::test(start_paused = true)]
    async fn a_page_that_stops_reading_is_dropped() {
        let viewer = Viewer::new_inline(ViewerConfig::new("Bot"));
        let (addr, _stop) = serve_viewer(&viewer).await;
        let handles = || Arc::strong_count(&viewer.inner);
        // what the server holds after a page that left as it should (its routes hold some)
        let mut page = watch_page(&viewer, addr).await;
        page.close(None).await.unwrap();
        pass(10).await;
        let before = handles();
        let page = watch_page(&viewer, addr).await;
        assert!(handles() > before);
        // more than the socket's buffers and the queue's limit
        for i in 0..40 {
            viewer.set_status("", &format!("{i}{}", "x".repeat(1 << 20)));
            pass(1).await;
        }
        assert_eq!(viewer.hub().streams(), 0);
        pass(10).await;
        assert_eq!(handles(), before, "its tasks ended");
        drop(page);
    }

    /// The same on a replay's socket.
    #[tokio::test(start_paused = true)]
    async fn a_silent_replay_page_is_dropped() {
        let dir = std::env::temp_dir().join(format!("ghast-replay-gone-{}", std::process::id()));
        let viewer = Viewer::new_inline(ViewerConfig::new("Bot").replay_dir(&dir));
        let name = crate::record::FeedRecorder::start(&viewer, &dir)
            .stop()
            .name;
        let (addr, _stop) = serve_viewer(&viewer).await;
        let url = format!("ws://{addr}/ws?replay={name}");
        let (page, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        while viewer.status().viewers == 0 {
            pass(1).await;
        }
        pass(120).await;
        assert_eq!(viewer.status().viewers, 1);
        pass(60).await;
        assert_eq!(viewer.status().viewers, 0);
        drop(page);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
