//! The real resource pack download (feature `resource-pack-download`), as the vanilla client
//! does it: `HttpUtil.downloadFile` / `DownloadedPackSource` (26.x), `NetworkUtils
//! .downloadResourcePack` with `ClientBuiltinResourcePackProvider.download` (1.16) or
//! `ResourcePackLoader.downloadResourcePack` (1.8, 1.12). One batch at a time, its packs one
//! after another (vanilla's download queue runs on one consecutive executor).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ghast_auth::connect::{Connector, TargetAddr};
use sha1::{Digest, Sha1};
use tokio::io::AsyncWriteExt;

use crate::version::GameVersion;

/// How packs are downloaded ([`crate::Client::download_resource_packs`]).
///
/// ```
/// use std::time::Duration;
/// use ghast_client::packs::PackDownload;
///
/// let download = PackDownload::new()
///     .timeout(Duration::from_secs(120))
///     .save_to("packs");
/// # let _ = download;
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackDownload {
    max_size: Option<u64>,
    timeout: Duration,
    connect_timeout: Duration,
    save_to: Option<PathBuf>,
    allow_local: bool,
}

impl Default for PackDownload {
    fn default() -> Self {
        Self::new()
    }
}

impl PackDownload {
    /// The vanilla size cap of the version, a 5 minute time-out per pack (vanilla has none),
    /// 30 s to connect, the body discarded after hashing, local hosts refused.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_size: None,
            timeout: Duration::from_secs(300),
            connect_timeout: Duration::from_secs(30),
            save_to: None,
            allow_local: false,
        }
    }

    /// Download from local hosts too (default `false`). By default a pack URL, or a redirect,
    /// whose host is local (`localhost`, a loopback, private, link-local, site-local or
    /// carrier-grade NAT `100.64.0.0/10` address, anything in `0.0.0.0/8`, and the
    /// IPv4-mapped / IPv4-compatible IPv6 forms of these; wider than
    /// [`TargetAddr::is_local`]) fails the download without a connection, so a server
    /// cannot make the bot send requests into its own network. A host name that only resolves
    /// to a local address is not caught. Turn it on for a server that serves its packs from
    /// the bot's own host or network (a lab).
    #[must_use]
    pub const fn allow_local(mut self, allow: bool) -> Self {
        self.allow_local = allow;
        self
    }

    /// The size cap in bytes (default the version's: 50 MiB on 1.8 – 1.12, 100 MiB on 1.16,
    /// 250 MiB on 26.x). A larger announced or received size fails the download.
    #[must_use]
    pub const fn max_size(mut self, bytes: u64) -> Self {
        self.max_size = Some(bytes);
        self
    }

    /// The time-out for one pack (connect, redirects and body).
    #[must_use]
    pub const fn timeout(mut self, d: Duration) -> Self {
        self.timeout = d;
        self
    }

    /// The time-out for one TCP connect (and proxy negotiation).
    #[must_use]
    pub const fn connect_timeout(mut self, d: Duration) -> Self {
        self.connect_timeout = d;
        self
    }

    /// Keep each downloaded pack in `dir` as `<sha1 hex>` (the directory is created).
    ///
    /// The body is written to a temp file in `dir` first and removed when the download fails
    /// or is dropped; on Windows a download dropped mid-write can leave that `.tmp` file
    /// behind (the file is still open while it is removed).
    #[must_use]
    pub fn save_to(mut self, dir: impl Into<PathBuf>) -> Self {
        self.save_to = Some(dir.into());
        self
    }
}

/// The version's size cap (`NetworkUtils` / `HttpUtil` callers).
const fn vanilla_max_size(v: GameVersion) -> u64 {
    match v {
        GameVersion::V1_8_9 | GameVersion::V1_12_1 | GameVersion::V1_12_2 => 52_428_800,
        GameVersion::V1_16_2 | GameVersion::V1_16_3 | GameVersion::V1_16_5 => 104_857_600,
        _ => 262_144_000,
    }
}

/// The client fails a pack whose body does not match the announced SHA-1: 1.16 and 26.x.
/// 1.8.9 never checks after a download; 1.12 checks, deletes the file, but its handler waits
/// on the download alone and answers "loaded" anyway.
const fn verifies_hash(v: GameVersion) -> bool {
    !matches!(
        v,
        GameVersion::V1_8_9 | GameVersion::V1_12_1 | GameVersion::V1_12_2
    )
}

/// `X-Minecraft-Pack-Format` (`SharedConstants` pack version; 26.x `PackFormat.toString`).
const fn pack_format(v: GameVersion) -> Option<&'static str> {
    match v {
        GameVersion::V1_8_9 | GameVersion::V1_12_1 | GameVersion::V1_12_2 => None,
        GameVersion::V1_16_2 | GameVersion::V1_16_3 | GameVersion::V1_16_5 => Some("6"),
        GameVersion::V26_1 => Some("84.0"),
        GameVersion::V26_2 => Some("88.0"),
        GameVersion::V26_3 => Some("97.1"),
        GameVersion::V26_4 => Some("104.0"),
    }
}

/// The headers the vanilla client sets on a pack request, plus what its HTTP stack adds
/// (`HttpURLConnection`: `Accept`, `Connection`, and on 1.8 – 1.12 its own `User-Agent`).
/// 1.8.9 / 1.12: `MinecraftClient.getSessionInfoMap` / `ResourcePackLoader` (name, UUID,
/// version); 1.16: `ClientBuiltinResourcePackProvider.getDownloadHeaders`; 26.x:
/// `DownloadedPackSource.createDownloadHeaders` (both: plus version id, pack format and
/// `Minecraft Java/<version>`). The UUID is written without dashes, like the session's.
pub(crate) fn headers(v: GameVersion, name: &str, uuid: uuid::Uuid) -> Vec<(&'static str, String)> {
    let mut h = vec![
        ("X-Minecraft-Username", name.to_owned()),
        ("X-Minecraft-UUID", uuid.simple().to_string()),
        ("X-Minecraft-Version", v.name().to_owned()),
    ];
    if let Some(format) = pack_format(v) {
        h.push(("X-Minecraft-Version-ID", v.name().to_owned()));
        h.push(("X-Minecraft-Pack-Format", format.to_owned()));
        h.push(("User-Agent", format!("Minecraft Java/{}", v.name())));
    } else {
        // Java 8's `HttpURLConnection` default (the launcher's legacy runtime, 8u51).
        h.push(("User-Agent", "Java/1.8.0_51".to_owned()));
    }
    // 1.8 – 1.16 run on Java 8, whose default Accept differs from later runtimes'.
    let java8 = matches!(
        v,
        GameVersion::V1_8_9
            | GameVersion::V1_12_1
            | GameVersion::V1_12_2
            | GameVersion::V1_16_2
            | GameVersion::V1_16_3
            | GameVersion::V1_16_5
    );
    h.push((
        "Accept",
        if java8 {
            "text/html, image/gif, image/jpeg, *; q=.2, */*; q=.2"
        } else {
            "*/*"
        }
        .to_owned(),
    ));
    h.push(("Connection", "keep-alive".to_owned()));
    h
}

/// One pack of a batch.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub(crate) offer: u32,
    pub(crate) url: String,
    /// The announced SHA-1 (40 hex digits), if any.
    pub(crate) hash: Option<[u8; 20]>,
}

/// A pack that was downloaded.
#[derive(Debug, Clone)]
pub(crate) struct Fetched {
    pub(crate) size: u64,
    pub(crate) sha1: [u8; 20],
    pub(crate) saved: Option<PathBuf>,
}

/// A batch's outcome, per offer in order.
#[derive(Debug)]
pub(crate) struct BatchResult {
    pub(crate) batch: Vec<u32>,
    pub(crate) results: Vec<(u32, Result<Fetched, String>)>,
}

/// What every download of a session needs.
#[derive(Debug)]
pub(crate) struct DownloadCtx {
    pub(crate) config: PackDownload,
    pub(crate) connector: Connector,
    pub(crate) version: GameVersion,
    pub(crate) headers: Vec<(&'static str, String)>,
    /// The session's HTTP clients, built on first use: `[direct, through the proxy]`.
    pub(crate) clients: std::sync::Mutex<[Option<reqwest::Client>; 2]>,
}

impl DownloadCtx {
    pub(crate) fn new(
        config: PackDownload,
        connector: Connector,
        version: GameVersion,
        headers: Vec<(&'static str, String)>,
    ) -> Self {
        Self {
            config,
            connector,
            version,
            headers,
            clients: std::sync::Mutex::new([None, None]),
        }
    }

    /// The HTTP client of a route (one per route per session).
    fn client(&self, via_proxy: bool) -> Result<reqwest::Client, String> {
        let mut clients = self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let slot = &mut clients[usize::from(via_proxy)];
        if let Some(c) = slot {
            return Ok(c.clone());
        }
        let c = http_client(self, via_proxy)?;
        *slot = Some(c.clone());
        Ok(c)
    }
}

/// One pack's download future.
type FetchFuture = std::pin::Pin<Box<dyn Future<Output = Result<Fetched, String>> + Send>>;

/// A running batch: its packs one after another, each its own future so a pack the server
/// no longer wants can be dropped ([`Batch::cancel`]) without holding up the rest. The state
/// lives here, so [`Batch::run`] may be dropped and called again.
pub(crate) struct Batch {
    jobs: std::collections::VecDeque<Job>,
    batch: Vec<u32>,
    results: Vec<(u32, Result<Fetched, String>)>,
    current: Option<(u32, FetchFuture)>,
}

impl Batch {
    pub(crate) fn new(jobs: Vec<Job>) -> Self {
        Self {
            batch: jobs.iter().map(|j| j.offer).collect(),
            jobs: jobs.into(),
            results: Vec::new(),
            current: None,
        }
    }

    /// Forgets `offers`: a queued one is never started, a running one is dropped (its
    /// connection closes), a finished one's result is not reported.
    pub(crate) fn cancel(&mut self, offers: &[u32]) {
        self.jobs.retain(|j| !offers.contains(&j.offer));
        self.batch.retain(|o| !offers.contains(o));
        self.results.retain(|r| !offers.contains(&r.0));
        if self.current.as_ref().is_some_and(|c| offers.contains(&c.0)) {
            self.current = None;
        }
    }

    /// Nothing is left to run or to report.
    pub(crate) fn is_spent(&self) -> bool {
        self.current.is_none() && self.jobs.is_empty() && self.results.is_empty()
    }

    /// Downloads the rest of the batch (cancel-safe).
    pub(crate) async fn run(&mut self, ctx: &Arc<DownloadCtx>) -> BatchResult {
        loop {
            if self.current.is_none() {
                let Some(job) = self.jobs.pop_front() else {
                    return BatchResult {
                        batch: std::mem::take(&mut self.batch),
                        results: std::mem::take(&mut self.results),
                    };
                };
                let ctx = ctx.clone();
                let offer = job.offer;
                let fut: FetchFuture = Box::pin(async move {
                    match tokio::time::timeout(ctx.config.timeout, fetch(&ctx, &job)).await {
                        Ok(r) => r,
                        Err(_) => Err("timed out".to_owned()),
                    }
                });
                self.current = Some((offer, fut));
            }
            if let Some((offer, fut)) = &mut self.current {
                let r = fut.await;
                let offer = *offer;
                self.current = None;
                self.results.push((offer, r));
            }
        }
    }
}

/// The URL's host is local and local hosts are not allowed.
fn refused(config: &PackDownload, t: &TargetAddr) -> bool {
    !config.allow_local
        && (t.is_local() || matches!(t, TargetAddr::Ip(a) if local_for_download(a.ip())))
}

/// Addresses a pack URL may not name without `allow_local`: wider than
/// [`TargetAddr::is_local`] (which the proxy policy uses and stays as it is). Adds every
/// address that reaches this machine or its networks: `0.0.0.0/8` (Linux connects
/// `0.0.0.0` to the loopback), carrier-grade NAT `100.64.0.0/10` (used for a user's own
/// machines by overlay VPNs), IPv6 site-local `fec0::/10`, and the IPv4-mapped and
/// IPv4-compatible IPv6 forms of every refused IPv4 address.
fn local_for_download(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    fn v4(a: Ipv4Addr) -> bool {
        let [o0, o1, ..] = a.octets();
        o0 == 0
            || a.is_loopback()
            || a.is_private()
            || a.is_link_local()
            || (o0 == 100 && o1 & 0xC0 == 64)
    }
    match ip {
        IpAddr::V4(a) => v4(a),
        IpAddr::V6(a) => {
            // `::ffff:a.b.c.d` and the deprecated `::a.b.c.d` (`::` and `::1` included:
            // they map into 0.0.0.0/8).
            if let Some(mapped) = a.to_ipv4() {
                return v4(mapped);
            }
            a.is_loopback()
                || a.is_unique_local()
                || a.is_unicast_link_local()
                || a.segments()[0] & 0xFFC0 == 0xFEC0
        }
    }
}

/// Where a URL's connection goes.
fn target_of(url: &reqwest::Url) -> Option<TargetAddr> {
    let port = url.port_or_known_default()?;
    let host = url.host_str()?;
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    TargetAddr::new(host, port).ok()
}

/// The HTTP client for one route: through the SOCKS5 proxy with remote DNS (`socks5h`), or
/// direct; never the environment's proxies.
fn http_client(ctx: &DownloadCtx, via_proxy: bool) -> Result<reqwest::Client, String> {
    let mut headers = reqwest::header::HeaderMap::new();
    for (k, v) in &ctx.headers {
        let v = reqwest::header::HeaderValue::from_str(v).map_err(|e| e.to_string())?;
        headers.insert(*k, v);
    }
    let connector = ctx.connector.clone();
    let config = ctx.config.clone();
    // `HttpURLConnection` follows up to 20 redirects and never across protocols; a redirect
    // to a host the proxy policy routes differently is refused, so the route never changes;
    // a redirect to a local host is refused like the first URL.
    let redirects = reqwest::redirect::Policy::custom(move |attempt| {
        // `previous` holds the URLs requested so far, the first one included.
        if attempt.previous().len() >= 20 {
            return attempt.error("too many redirects");
        }
        let scheme = attempt.previous().first().map(reqwest::Url::scheme);
        if scheme.is_some_and(|s| s != attempt.url().scheme()) {
            return attempt.error("redirect to another protocol");
        }
        let target = target_of(attempt.url());
        if target.as_ref().is_some_and(|t| refused(&config, t)) {
            return attempt.error("redirect to a local host");
        }
        match target.and_then(|t| connector.plan(&t)) {
            Some(p) if p == via_proxy => attempt.follow(),
            _ => attempt.error("redirect to a host on another route"),
        }
    });
    let mut b = reqwest::Client::builder()
        .no_proxy()
        .default_headers(headers)
        .http1_title_case_headers()
        .redirect(redirects)
        .connect_timeout(ctx.config.connect_timeout);
    if via_proxy {
        let Some(proxy) = ctx.connector.proxy() else {
            return Err("no proxy".to_owned());
        };
        let mut url = reqwest::Url::parse(&format!("socks5h://{}", proxy.addr()))
            .map_err(|e| format!("proxy address: {e}"))?;
        if let Some(auth) = proxy.auth() {
            // Percent-encoded here, decoded by reqwest.
            url.set_username(auth.username())
                .and_then(|()| url.set_password(Some(auth.password().expose())))
                .map_err(|()| "proxy credentials".to_owned())?;
        }
        b = b.proxy(reqwest::Proxy::all(url).map_err(|e| format!("proxy: {e}"))?);
    }
    b.build().map_err(|e| e.to_string())
}

/// One pack: request, size cap, SHA-1, optional save.
async fn fetch(ctx: &DownloadCtx, job: &Job) -> Result<Fetched, String> {
    let url = reqwest::Url::parse(&job.url).map_err(|e| format!("bad URL: {e}"))?;
    let target = target_of(&url).ok_or("URL without a host")?;
    if refused(&ctx.config, &target) {
        return Err(format!(
            "{target} is a local host (PackDownload::allow_local is off)"
        ));
    }
    let via_proxy = ctx
        .connector
        .plan(&target)
        .ok_or("the proxy policy needs a proxy for this host and none is set")?;
    let client = ctx.client(via_proxy)?;
    let mut resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let max = ctx
        .config
        .max_size
        .unwrap_or_else(|| vanilla_max_size(ctx.version));
    if let Some(len) = resp.content_length()
        && len > max
    {
        return Err(format!("size {len} over the limit {max}"));
    }
    // The temp file is this download's own (a name no other session or process uses,
    // created new) and goes away on every way out but the final rename, a time-out included.
    let mut file = match &ctx.config.save_to {
        Some(dir) => {
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|e| e.to_string())?;
            let tmp = TempFile(Some(dir.join(temp_name())));
            let f = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(tmp.path())
                .await
                .map_err(|e| e.to_string())?;
            Some((f, tmp))
        }
        None => None,
    };
    let mut hasher = Sha1::new();
    let mut size = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        size += chunk.len() as u64;
        if size > max {
            return Err(format!("body over the limit {max}"));
        }
        hasher.update(&chunk);
        if let Some((f, _)) = &mut file {
            f.write_all(&chunk).await.map_err(|e| e.to_string())?;
        }
    }
    let sha1: [u8; 20] = hasher.finalize().into();
    if verifies_hash(ctx.version)
        && let Some(want) = job.hash
        && want != sha1
    {
        return Err("hash mismatch".to_owned());
    }
    let saved = match (file, &ctx.config.save_to) {
        (Some((mut f, mut tmp)), Some(dir)) => {
            f.flush().await.map_err(|e| e.to_string())?;
            drop(f);
            let name: String = sha1.iter().map(|b| format!("{b:02x}")).collect();
            let path = dir.join(name);
            tokio::fs::rename(tmp.path(), &path)
                .await
                .map_err(|e| e.to_string())?;
            tmp.0 = None;
            Some(path)
        }
        _ => None,
    };
    Ok(Fetched { size, sha1, saved })
}

/// A temp file name no other download uses: the process id and a process-wide counter.
fn temp_name() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("download-{}-{n}.tmp", std::process::id())
}

/// Removes the temp file when dropped (unless it was renamed: `None`).
struct TempFile(Option<PathBuf>);

impl TempFile {
    fn path(&self) -> &std::path::Path {
        self.0.as_deref().unwrap_or(std::path::Path::new(""))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests;
