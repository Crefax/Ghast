//! HTTP + WebSocket server of a viewer.
//!
//! ```text
//! GET /                 the page (?mode=fp first person | tp third person | free; ?replay=<name>)
//! GET /status           {running, port, viewers, inGame, account}
//! GET /v2/<file>        script, worker, block data and texture pack (content-hashed names)
//! GET /v2/<id>.json     the manifest of the files built from a version's own client jar (`26.4.1`);
//!                       the first request builds them, 503 `{error}` when there is no jar
//! GET /skins/<sha>.png  player skins and capes the feed downloaded
//! GET /replays          the recordings as JSON, newest first
//! WS  /ws               the live stream; ?replay=<name>&t=<ms>&speed=<x>: a recording instead
//! ```
//!
//! With a token every request must carry it. Without one, requests of other web sites are refused
//! (`own_page`).
//!
//! The page may only send clock pings, flow-control ACKs, which panels it wants and (on a
//! recording) playback controls; nothing reaches the Minecraft connection.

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
use tokio::time::Instant;

use crate::Viewer;
use crate::assets::Assets;
use crate::assets::store::AssetStore;
use crate::assets::versions::AssetVersion;
use crate::protocol::{Reader, Writer, c, s};
use crate::replay::{ReplayCmd, ReplayStream};
use crate::skins::SkinStore;
use crate::stream::{DEFAULT_WINDOW, Out, SOFT_BUFFER};

/// The running server of a viewer.
#[derive(Default)]
pub(crate) struct Control {
    state: Mutex<ControlState>,
    replays: AtomicUsize,
    browsers: Mutex<Browsers>,
    start_lock: tokio::sync::Mutex<()>,
}

/// How long the server waits for a page that vanished: a phone that was locked, a laptop that
/// sleeps. (One that is closed says so.)
const BACK_WITHIN: Duration = Duration::from_secs(30 * 60);
/// Browsers remembered at most.
const BROWSERS: usize = 64;

/// The browsers that had a page, by what they call themselves (`User-Agent`).
#[derive(Default)]
struct Browsers {
    pages: u64,
    list: Vec<Browser>,
}

struct Browser {
    agent: String,
    /// Its newest page: the number, and when it came.
    page: u64,
    came: Instant,
    /// When a page of it vanished that nobody replaced yet.
    lost: Option<Instant>,
}

impl Browsers {
    /// A page comes; returns its number.
    fn came(&mut self, agent: &str) -> u64 {
        self.pages += 1;
        self.list.retain(|b| b.agent != agent);
        if self.list.len() >= BROWSERS {
            self.list.remove(0);
        }
        self.list.push(Browser {
            agent: agent.to_string(),
            page: self.pages,
            came: Instant::now(),
            lost: None,
        });
        self.pages
    }

    /// A page is gone without a word; it was last heard of at `heard`. When its browser opened a newer
    /// one after that, it came back already: a broken connection is often noticed last. (One opened
    /// while this one was still there is just another tab, or another person's.)
    fn vanished(&mut self, agent: &str, page: u64, heard: Instant) {
        if let Some(b) = self.list.iter_mut().find(|b| b.agent == agent)
            && (b.page == page || b.came < heard)
        {
            b.lost = Some(Instant::now());
        }
    }

    /// Whether one that vanished may still come back.
    fn awaited(&self) -> bool {
        let mut lost = self.list.iter().filter_map(|b| b.lost);
        lost.any(|t| t.elapsed() < BACK_WITHIN)
    }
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

    fn browsers(&self) -> std::sync::MutexGuard<'_, Browsers> {
        self.browsers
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
    let store = AssetStore::of(v);
    let a = tokio::task::spawn_blocking(move || Assets::load(&store))
        .await
        .map_err(std::io::Error::other)?;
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

impl App {
    /// The socket of a page that comes, in a browser that calls itself `agent`.
    fn page(&self, agent: &str, sock: WebSocket) -> (PageSocket, WsOut) {
        let number = self.viewer.control().browsers().came(agent);
        PageSocket::new(sock, agent.to_string(), number)
    }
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

/// How long a stop waits for requests under way. Without an end to it, a client that sends half a
/// request and then nothing holds it up for as long as it likes.
const STOP_WITHIN: Duration = Duration::from_secs(5);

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
    let mut server = tokio::spawn(async move {
        let r = axum::serve(listener, router)
            .with_graceful_shutdown(async move { q.raised().await })
            .await;
        if let Err(e) = r {
            log::warn!("[viewer] server: {e}");
        }
    });
    // the idle stop: no page for `idle`, and none that will want to go on
    *ctl.browsers() = Browsers::default();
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
            if quiet >= idle && !v.control().browsers().awaited() {
                log::info!("[viewer] stopped (nobody watching)");
                let mut g = v.control().lock();
                g.addr = None;
                g.shutdown = None;
                g.done = None;
                break;
            }
        }
        raise.send_replace(true);
        let ended = tokio::time::timeout(STOP_WITHIN, &mut server).await;
        if ended.is_err() {
            log::debug!("[viewer] stopped with a request under way");
            server.abort();
        }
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

/// The cookie's name for a token. A browser sends the cookies of a host to all of its ports: under one
/// name the page of a second bot would take the first one's token away.
fn cookie_name(token: &str) -> String {
    use sha1::Digest as _;
    let hash = &sha1::Sha1::digest(token.as_bytes())[..4];
    let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    format!("{COOKIE}_{hash}")
}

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
            // (by its value: there may be other bots' beside it, and one of an earlier release)
            if let Some((_, v)) = part
                .trim()
                .strip_prefix(COOKIE)
                .and_then(|r| r.split_once('='))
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
        && let Ok(v) = HeaderValue::from_str(&format!(
            "{}={t}; Path=/; HttpOnly; SameSite=Strict",
            cookie_name(t)
        ))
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
    let gz_ok = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| h.split(',').any(|p| p.trim().starts_with("gzip")));
    if let Some(a) = app.assets.get(&file) {
        let (body, gz) = match (&a.gzip, gz_ok) {
            (Some(g), true) => (g.clone(), true),
            _ => (a.body.clone(), false),
        };
        return asset(a.content_type, body, gz);
    }
    match AssetVersion::of_file(&file) {
        Some(v) => data_set(&app, v, file, gz_ok).await,
        None => plain(StatusCode::NOT_FOUND, "not found"),
    }
}

/// A file of a version's data set. The first request for one builds the set, after a download if its
/// client jar is not there yet: the page asks for the manifest (`<id>.json`) and waits.
async fn data_set(app: &App, v: &'static AssetVersion, file: String, gz_ok: bool) -> Response {
    let store = AssetStore::of(&app.viewer);
    let manifest = file.strip_suffix(".json") == Some(v.id);
    let (tx, rx) = tokio::sync::oneshot::channel();
    // (a thread of its own: at its end the runtime would wait for a download on one of its own)
    let read = move || {
        let file = store.file(v, &file).and_then(|f| {
            let Some(f) = f else { return Ok(None) };
            let body = if gz_ok { f.gzip } else { f.unpacked()? };
            Ok(Some((f.content_type, Bytes::from(body))))
        });
        let _ = tx.send(file);
    };
    let thread = std::thread::Builder::new().name("viewer-assets".into());
    if let Err(e) = thread.spawn(read) {
        log::warn!("[viewer] {} assets: {e}", v.id);
    }
    let mut quit = app.quit.clone();
    let got = tokio::select! {
        got = rx => got,
        // (the thread goes on: what it builds is there for the next page)
        () = quit.raised() => {
            return plain(StatusCode::SERVICE_UNAVAILABLE, "the viewer stops");
        }
    };
    let Ok(Ok(found)) = got else {
        // (the store has logged why)
        let error = format!("no client jar for the {} assets: see the bot's log", v.id);
        let mut r = no_store(
            serde_json::json!({ "error": error })
                .to_string()
                .into_response(),
        );
        *r.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
        let json = HeaderValue::from_static("application/json; charset=utf-8");
        r.headers_mut().insert(header::CONTENT_TYPE, json);
        return r;
    };
    let Some((content_type, body)) = found else {
        return plain(StatusCode::NOT_FOUND, "not found");
    };
    let r = asset(content_type, body, gz_ok);
    // (the manifest is the one file whose name says nothing about its content)
    if manifest { no_store(r) } else { r }
}

/// A file under a name that changes with its content.
fn asset(content_type: &'static str, body: Bytes, gz: bool) -> Response {
    let mut r = Response::new(Body::from(body));
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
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
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|h| h.to_str().ok())
        .map(|h| h.chars().take(256).collect::<String>())
        .unwrap_or_default();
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
        return upgrade.on_upgrade(move |sock| async move {
            let page = app.page(&agent, sock);
            replay_socket(app, page, name, mode, from, speed).await;
        });
    }
    // the wire revision the page reads (one that does not say: 1)
    let revision = q.get("proto").and_then(|p| p.parse().ok()).unwrap_or(1);
    upgrade.on_upgrade(move |sock| async move {
        let page = app.page(&agent, sock);
        live_socket(app, page, mode, revision).await;
    })
}

// ---- sockets -----------------------------------------------------------------------------------

/// A page nothing was heard of for this long is gone. A page pings every second, in a background
/// tab about once a minute, and any browser answers [`ASK_AFTER`]'s ping by itself.
const GONE_AFTER: Duration = Duration::from_secs(150);
/// A silent page is asked for a sign of life this often.
const ASK_AFTER: Duration = Duration::from_secs(50);
/// How long a page that is left may take for what is queued (the close message at its end).
const LAST_WORDS: Duration = Duration::from_secs(5);

/// How a page went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// It was closed, or sent away for what it said.
    Closed,
    /// Its connection broke or fell silent, it was too slow, or it closed with a code of its own: it
    /// will want to connect again. A phone's browser does the first two when it is locked.
    Vanished,
}

impl Left {
    /// By the page's `Close`. A tab that is closed or goes elsewhere says 1001, a script that is
    /// done 1000 or nothing.
    fn by(frame: Option<&CloseFrame>) -> Left {
        match frame.map_or(1005, |f| f.code) {
            1000 | 1001 | 1005 => Left::Closed,
            _ => Left::Vanished,
        }
    }
}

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
    /// Its browser and its number ([`Browsers`]).
    agent: String,
    number: u64,
    /// When it last sent anything.
    heard: Instant,
    left: Left,
}

impl PageSocket {
    fn new(sock: WebSocket, agent: String, number: u64) -> (Self, WsOut) {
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
            agent,
            number,
            heard: Instant::now(),
            left: Left::Vanished,
        };
        (page, out)
    }

    /// The next message of the page; `None` once it left, is gone or was cut off.
    async fn next(&mut self) -> Option<Message> {
        let mut silent = Duration::ZERO;
        loop {
            tokio::select! {
                m = self.stream.next() => {
                    let m = m?.ok()?;
                    self.heard = Instant::now();
                    if let Message::Close(frame) = &m {
                        self.left = Left::by(frame.as_ref());
                    }
                    return Some(m);
                }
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

    fn close(&mut self, code: u16, reason: &'static str) {
        self.left = Left::Closed;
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

    /// Notes how the page went, before it no longer counts as watching.
    fn went(&self, ctl: &Control) {
        if self.left == Left::Vanished {
            (ctl.browsers()).vanished(&self.agent, self.number, self.heard);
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

/// Answers a clock ping, unless the page has a lot to take first: an answer behind all that says
/// nothing about the clock, and for a page that takes nothing at all they would pile up.
fn answer(page: &mut dyn Out, client: f64) {
    if page.buffered() < SOFT_BUFFER {
        page.send(pong(client));
    }
}

async fn live_socket(app: App, page: (PageSocket, WsOut), mode: String, revision: u32) {
    let (mut page, mut pongs) = page;
    let out = pongs.clone();
    let hub = Arc::clone(app.viewer.hub());
    let id = hub.add_revision(revision, Box::new(out), &mode, DEFAULT_WINDOW, true);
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
                let (number, mask) = (r.f64(), Reader::new(&b[1..]).u32());
                match (ty, number, mask) {
                    (c::PING, Ok(t), _) => {
                        answer(&mut pongs, t);
                        hub.alive(id);
                    }
                    (c::ACK, Ok(n), _) => hub.ack(id, n),
                    (c::WANT, _, Ok(channels)) => hub.want(id, channels),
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
    page.went(app.viewer.control());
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
    page: (PageSocket, WsOut),
    name: String,
    mode: String,
    from: f64,
    speed: f64,
) {
    let (mut page, out) = page;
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
                    // (a recording plays as it was made)
                    c::ACK | c::WANT => {}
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
    page.went(ctl);
    page.leave().await;
    ctl.replays.fetch_sub(1, Ordering::Relaxed);
    log::info!("[viewer] replay {name} closed ({} KB sent)", bytes / 1024);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ViewerConfig;
    use std::io::{Read as _, Write as _};

    /// A server on a free loopback port, and its shutdown signal.
    async fn serve(token: Option<&str>) -> (SocketAddr, watch::Sender<bool>) {
        let mut cfg = ViewerConfig::new("Bot");
        cfg.token = token.map(str::to_string);
        serve_viewer(&Viewer::new_inline(cfg)).await
    }

    async fn serve_viewer(viewer: &Viewer) -> (SocketAddr, watch::Sender<bool>) {
        let (stop, quit) = watch::channel(false);
        let app = App {
            viewer: viewer.clone(),
            assets: Arc::new(Assets::embedded()),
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

    /// Head and body of the answer to `GET path`.
    async fn get(addr: SocketAddr, path: &str, headers: &str) -> (String, Vec<u8>) {
        let req =
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{headers}\r\n");
        let answer = tokio::task::spawn_blocking(move || {
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut all = Vec::new();
            s.read_to_end(&mut all).unwrap();
            all
        });
        let answer = answer.await.unwrap();
        let end = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8(answer[..end].to_vec()).unwrap();
        (head.to_ascii_lowercase(), answer[end + 4..].to_vec())
    }

    /// The first request for a version's manifest builds its files, and the manifest names them.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_files_of_a_version() {
        use crate::assets::jar::tests::{scratch, zip};

        let dir = scratch("server-assets");
        let jar = zip(&[("version.json", br#"{"id": "1.16.5"}"#)]);
        std::fs::write(dir.join("1.16.5.jar"), jar).unwrap();
        let cfg = ViewerConfig::new("Bot")
            .cache_dir(dir.join("cache"))
            .client_jar_dir(&dir);
        // (nothing may be downloaded here)
        let nowhere = "socks5h://127.0.0.1:1".parse().unwrap();
        let (addr, _stop) = serve_viewer(&Viewer::with_download_proxy(cfg, nowhere)).await;

        let (head, body) = get(addr, "/v2/1.16.5.json", "").await;
        assert!(head.starts_with("http/1.1 200"), "{head}");
        assert!(head.contains("cache-control: no-store"), "{head}");
        assert!(head.contains("content-type: application/json"), "{head}");
        let manifest: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(manifest["id"], "1.16.5");
        let blocks = format!("/v2/{}", manifest["files"]["blocks"].as_str().unwrap());
        let (head, plain) = get(addr, &blocks, "").await;
        assert!(head.contains("immutable"), "{head}");
        assert!(!head.contains("content-encoding"), "{head}");
        let parsed: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert!(parsed["blocks"].as_array().unwrap().len() > 700);
        let (head, packed) = get(addr, &blocks, "Accept-Encoding: br, gzip\r\n").await;
        assert!(head.contains("content-encoding: gzip"), "{head}");
        let mut unpacked = Vec::new();
        flate2::read::GzDecoder::new(&packed[..])
            .read_to_end(&mut unpacked)
            .unwrap();
        assert_eq!(unpacked, plain);

        let (head, body) = get(addr, "/v2/1.8.9.json", "").await;
        assert!(head.starts_with("http/1.1 503"), "no jar: {head}");
        let error: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains("1.8.9"),
            "{error}"
        );
        for other in [
            "/v2/blocks-1.16.5.0123456789.json",
            "/v2/26.4.json",
            "/v2/x",
        ] {
            let (head, _) = get(addr, other, "").await;
            assert!(head.starts_with("http/1.1 404"), "{other}: {head}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two bots on one host: a browser sends both cookies to both.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bots_of_a_host_keep_their_cookies() {
        let (one, _stop1) = serve(Some("one")).await;
        let (two, _stop2) = serve(Some("two")).await;
        let mut cookies = Vec::new();
        for (addr, path) in [(one, "/?token=one"), (two, "/?token=two")] {
            let (head, _) = get(addr, path, "").await;
            let set = head.lines().find_map(|l| l.strip_prefix("set-cookie: "));
            let cookie = set.and_then(|c| c.split(';').next()).unwrap();
            cookies.push(cookie.to_string());
        }
        let name = |c: &str| c.split('=').next().unwrap().to_string();
        assert_ne!(name(&cookies[0]), name(&cookies[1]));
        let both = format!("Cookie: {}\r\n", cookies.join("; "));
        for addr in [one, two] {
            let head = format!("Host: {addr}\r\n{both}");
            assert_eq!(get_code(addr, "/status", &head).await, 200);
            // the name of earlier releases, and somebody else's token
            let old = |t: &str| format!("Host: {addr}\r\nCookie: {COOKIE}={t}\r\n");
            let own = if addr == one { "one" } else { "two" };
            assert_eq!(get_code(addr, "/status", &old(own)).await, 200);
            assert_eq!(get_code(addr, "/status", &old("three")).await, 401);
        }
    }

    /// A viewer started as a bot does it, with its cache in `dir`.
    async fn started(dir: &std::path::Path) -> (Viewer, SocketAddr) {
        let cfg = ViewerConfig::new("Bot")
            .cache_dir(dir.join("cache"))
            .client_jar_dir(dir)
            .idle(Duration::MAX);
        // (nothing may be downloaded here)
        let nowhere = "socks5h://127.0.0.1:1".parse().unwrap();
        let viewer = Viewer::with_download_proxy(cfg, nowhere);
        let addr = viewer.start().await.unwrap();
        (viewer, addr)
    }

    /// Anybody who reaches the port can send half a request and then nothing.
    #[tokio::test(start_paused = true)]
    async fn half_a_request_does_not_hold_up_a_stop() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let dir = crate::assets::jar::tests::scratch("server-half");
        let (viewer, addr) = started(&dir).await;
        let mut half = tokio::net::TcpStream::connect(addr).await.unwrap();
        half.write_all(b"GET / HTTP/1.1\r\nHost:").await.unwrap();
        // (once a later one is answered, the server has the half one)
        let mut whole = tokio::net::TcpStream::connect(addr).await.unwrap();
        let request = format!("GET /status HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        whole.write_all(request.as_bytes()).await.unwrap();
        let mut head = [0; 12];
        whole.read_exact(&mut head).await.unwrap();
        assert_eq!(&head, b"HTTP/1.1 200");
        let stopped = tokio::time::timeout(Duration::from_secs(600), viewer.stop()).await;
        assert!(stopped.is_ok(), "still waiting");
        assert!(!viewer.status().running);
        drop(half);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Nor does a page that waits for its files: a jar may take minutes to come, here because
    /// another bot is at it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_slow_jar_does_not_hold_up_a_stop() {
        use crate::assets::jar::tests::{scratch, zip};
        use tokio::io::AsyncWriteExt as _;
        let dir = scratch("server-slow-jar");
        let jar = zip(&[("version.json", br#"{"id": "1.16.5"}"#)]);
        std::fs::write(dir.join("1.16.5.jar"), jar).unwrap();
        let (viewer, addr) = started(&dir).await;
        std::fs::create_dir_all(dir.join("cache")).unwrap();
        let other_bot = std::fs::File::create(dir.join("cache/1.16.5.lock")).unwrap();
        other_bot.lock().unwrap();
        let mut page = tokio::net::TcpStream::connect(addr).await.unwrap();
        let request = format!("GET /v2/1.16.5.json HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        page.write_all(request.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let t0 = std::time::Instant::now();
        viewer.stop().await;
        let took = t0.elapsed();
        assert!(took < STOP_WITHIN / 2, "{took:?}");
        drop(other_bot);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A page that pings and takes nothing does not fill the bot's memory.
    #[test]
    fn answers_do_not_pile_up() {
        /// What waits for the page.
        struct Stuck(usize);
        impl Out for Stuck {
            fn send(&mut self, frame: Bytes) -> bool {
                self.0 += frame.len();
                true
            }
            fn buffered(&self) -> usize {
                self.0
            }
            fn is_open(&self) -> bool {
                true
            }
            fn terminate(&mut self) {}
        }
        let mut page = Stuck(0);
        answer(&mut page, 0.0);
        let one = page.0;
        assert_eq!(one, pong(0.0).len());
        for i in 0..100_000 {
            answer(&mut page, f64::from(i));
        }
        assert!(page.0 < SOFT_BUFFER + one, "{} bytes", page.0);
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

    /// A page of a browser that calls itself `agent`.
    async fn page_in(viewer: &Viewer, addr: SocketAddr, agent: &str) -> PageSocket {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
        let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
        let name = agent.parse().unwrap();
        request.headers_mut().insert("User-Agent", name);
        let before = viewer.hub().streams();
        let (page, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        while viewer.hub().streams() == before {
            pass(1).await;
        }
        page
    }

    /// The server stops a minute after the last page was closed, but waits for one that vanished: a
    /// phone that was locked wants to go on.
    #[tokio::test(start_paused = true)]
    async fn a_locked_phone_finds_its_server() {
        let dir = crate::assets::jar::tests::scratch("server-idle");
        let viewer = Viewer::new_inline(ViewerConfig::new("Bot").cache_dir(&dir));
        let running = || viewer.status().running;
        const MINUTE: u32 = 60;

        // closed as a browser does it
        let addr = viewer.start().await.unwrap();
        let mut page = page_in(&viewer, addr, "phone").await;
        let away = tokio_tungstenite::tungstenite::protocol::CloseFrame {
            code: 1001.into(),
            reason: "".into(),
        };
        page.close(Some(away)).await.unwrap();
        pass(30).await;
        assert!(running());
        pass(MINUTE).await;
        assert!(!running(), "closed");

        // a connection that broke
        let addr = viewer.start().await.unwrap();
        drop(page_in(&viewer, addr, "phone").await);
        pass(20 * MINUTE).await;
        assert!(running() && viewer.status().viewers == 0);
        // it comes back, falls silent, and comes back before the server notices
        let silent = page_in(&viewer, addr, "phone").await;
        let mut page = page_in(&viewer, addr, "phone").await;
        page.close(None).await.unwrap();
        pass(4 * MINUTE).await;
        assert!(!running(), "the last one was closed");
        drop(silent);

        // nobody comes back
        let addr = viewer.start().await.unwrap();
        let silent = page_in(&viewer, addr, "phone").await;
        // (another browser's page says nothing about the phone)
        let mut other = page_in(&viewer, addr, "laptop").await;
        other.close(None).await.unwrap();
        pass(30 * MINUTE).await;
        assert!(running());
        pass(5 * MINUTE).await;
        assert!(!running());
        drop(silent);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A second tab that was opened and closed does not make the server forget the first one, which
    /// was there all the time.
    #[tokio::test(start_paused = true)]
    async fn a_second_tab_is_not_the_first_one_come_back() {
        use tokio_tungstenite::tungstenite::Message as Msg;
        let dir = crate::assets::jar::tests::scratch("server-tabs");
        let viewer = Viewer::new_inline(ViewerConfig::new("Bot").cache_dir(&dir));
        let addr = viewer.start().await.unwrap();
        let mut first = page_in(&viewer, addr, "phone").await;
        let mut second = page_in(&viewer, addr, "phone").await;
        second.close(None).await.unwrap();
        pass(1).await;
        let mut ping = vec![c::PING];
        ping.extend([0; 8]);
        first.send(Msg::Binary(ping.into())).await.unwrap();
        pass(1).await;
        // the phone is locked
        drop(first);
        pass(20 * 60).await;
        assert!(viewer.status().running && viewer.status().viewers == 0);
        pass(12 * 60).await;
        assert!(!viewer.status().running);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn browsers_are_not_kept_for_ever() {
        let mut b = Browsers::default();
        for i in 0..1000 {
            let page = b.came(&i.to_string());
            b.vanished(&i.to_string(), page, Instant::now());
        }
        assert_eq!(b.list.len(), BROWSERS);
        assert!(b.awaited());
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
