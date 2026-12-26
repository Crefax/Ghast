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
/// The HTTP request is the version's real client's byte for byte (`HttpURLConnection` on the
/// Java runtime the version shipped with: header order, case and values, the same on every
/// redirect hop), over HTTP/1.1 only; the TLS handshake of an `https` pack (rustls) does not
/// look like Java's. An unusual URL (spaces or non-ASCII characters not escaped, a `\`, `%2e%2e`
/// segments, a host in upper case) is sent in its normal form, where Java sends it as written.
///
/// What arrives is hashed, never opened: a body that is no resource pack (a web page answered
/// with 200) counts as loaded unless the server announced a hash it fails. The 1.16 and 26.x
/// clients report such a pack as failed.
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
    /// `Java/<version>` set by [`PackDownload::java8_version`].
    java8_agent: Option<String>,
}

/// Why [`PackDownload::java8_version`] refused a version string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum JavaVersionError {
    /// The string is empty.
    #[error("the Java version is empty")]
    Empty,
    /// The string holds a control character (a line break would end the header).
    #[error("the Java version holds a control character")]
    ControlCharacter,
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
            java8_agent: None,
        }
    }

    /// The `java.version` of the Java 8 runtime the download claims to run on, e.g.
    /// `"1.8.0_202"`; the request then sends `User-Agent: Java/<version>`.
    ///
    /// Other launchers and clients run the old versions on other Java 8 updates, so the line
    /// can be matched to the one being imitated. The default, `1.8.0_51`, is the official
    /// launcher's `jre-legacy` runtime on Windows x64 (its Linux build is 8u202, its macOS
    /// build 8u74). Only 1.8.9 and 1.12 use it, where the game sets no `User-Agent` and the
    /// runtime adds its own; 1.16 (`Minecraft Java/<version>`) and 26.x ignore it, the game
    /// sets its own line there.
    ///
    /// # Errors
    /// [`JavaVersionError`] when `version` is empty or holds a control character (CR, LF, …).
    pub fn java8_version(mut self, version: &str) -> Result<Self, JavaVersionError> {
        if version.is_empty() {
            return Err(JavaVersionError::Empty);
        }
        if version.chars().any(char::is_control) {
            return Err(JavaVersionError::ControlCharacter);
        }
        self.java8_agent = Some(format!("Java/{version}"));
        Ok(self)
    }

    /// Download from local hosts too (default `false`). By default a pack URL, or a redirect,
    /// whose host is local (`localhost`, a loopback, private, link-local, site-local or
    /// carrier-grade NAT `100.64.0.0/10` address, anything in `0.0.0.0/8`, and the
    /// IPv4-mapped / IPv4-compatible IPv6 forms of these; wider than
    /// [`TargetAddr::is_local`]) fails the download without a connection, so a server
    /// cannot make the bot send requests into its own network. On a direct route a host name
    /// is resolved first (with the connector's [`Resolve`](ghast_auth::connect::Resolve)) and
    /// refused when any of its addresses is local; the connection then goes to the checked
    /// addresses, so a name that answers a public address to one lookup and a local one to the
    /// next cannot slip through. Through the proxy the name is never resolved here (the proxy
    /// resolves it), so only its text is checked. Turn it on for a server that serves its
    /// packs from the bot's own host or network (a lab).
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

/// 1.8 – 1.12: `NetworkUtils.downloadResourcePack` logs the error page of an HTTP error and
/// returns, and takes the body of a redirect it does not follow for the pack, so the handler
/// answers "loaded" for both. Without any answer (no connection, too many redirects, a pack
/// over the size cap) the logging itself fails on the missing page and the download with it.
const fn ignores_error_answers(v: GameVersion) -> bool {
    matches!(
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
        GameVersion::V26_4 | GameVersion::V26_4_1 => Some("104.0"),
    }
}

/// The Java runtime the version's client ran on (the launcher's `javaVersion`): `jre-legacy`
/// (Java 8) for 1.8 – 1.16, Java 25 for 26.x.
const fn runtime(v: GameVersion) -> http::Runtime<'static> {
    match v {
        GameVersion::V1_8_9
        | GameVersion::V1_12_1
        | GameVersion::V1_12_2
        | GameVersion::V1_16_2
        | GameVersion::V1_16_3
        | GameVersion::V1_16_5 => http::JAVA_8,
        _ => http::JAVA_25,
    }
}

/// The request properties the vanilla client sets on a pack request, in the order
/// `HttpURLConnection` writes them (the order the game's header map iterates in); the HTTP
/// stack adds the rest of the head ([`http::request_head`]). 1.8.9 / 1.12:
/// `MinecraftClient.getSessionInfoMap` / `ResourcePackLoader` (name, UUID, version) in a Java 8
/// `HashMap`; 1.16: `ClientBuiltinResourcePackProvider.getDownloadHeaders` (plus version id,
/// pack format and `Minecraft Java/<version>`) in a `HashMap`; 26.x:
/// `DownloadedPackSource.createDownloadHeaders` (the same six) in a `Map.of`, whose order Java
/// draws once per JVM start: drawn here once per process. The UUID is written without dashes,
/// like the session's.
pub(crate) fn headers(v: GameVersion, name: &str, uuid: uuid::Uuid) -> Vec<(&'static str, String)> {
    headers_drawn(v, name, uuid, process_salt())
}

/// [`headers`] with the 26.x map's order drawn from `salt`.
fn headers_drawn(
    v: GameVersion,
    name: &str,
    uuid: uuid::Uuid,
    salt: u32,
) -> Vec<(&'static str, String)> {
    let value = |key: &str| match key {
        "X-Minecraft-Username" => name.to_owned(),
        "X-Minecraft-UUID" => uuid.simple().to_string(),
        "X-Minecraft-Pack-Format" => pack_format(v).unwrap_or_default().to_owned(),
        "User-Agent" => format!("Minecraft Java/{}", v.name()),
        // The version name and id are the same string on every supported version.
        _ => v.name().to_owned(),
    };
    let keys: Vec<&'static str> = match v {
        // A `HashMap` (16 buckets) iterates these in a fixed order (captured on Java 8).
        GameVersion::V1_8_9 | GameVersion::V1_12_1 | GameVersion::V1_12_2 => vec![
            "X-Minecraft-Version",
            "X-Minecraft-Username",
            "X-Minecraft-UUID",
        ],
        GameVersion::V1_16_2 | GameVersion::V1_16_3 | GameVersion::V1_16_5 => vec![
            "X-Minecraft-Version",
            "X-Minecraft-Version-ID",
            "X-Minecraft-Username",
            "X-Minecraft-Pack-Format",
            "User-Agent",
            "X-Minecraft-UUID",
        ],
        _ => map_of_order(&MAP_OF_KEYS, salt),
    };
    keys.into_iter().map(|k| (k, value(k))).collect()
}

/// The 26.x header keys in the order `createDownloadHeaders` passes them to `Map.of`.
const MAP_OF_KEYS: [&str; 6] = [
    "X-Minecraft-Username",
    "X-Minecraft-UUID",
    "X-Minecraft-Version",
    "X-Minecraft-Version-ID",
    "X-Minecraft-Pack-Format",
    "User-Agent",
];

/// Java's `String.hashCode` of an ASCII string.
fn java_hash(s: &str) -> i32 {
    s.bytes()
        .fold(0i32, |h, b| h.wrapping_mul(31).wrapping_add(i32::from(b)))
}

/// The iteration order of a Java 25 `Map.of(k1, v1, ...)` (`ImmutableCollections.MapN`):
/// the keys sit in a table of `4 * n` entries (`2 * n` key slots), each in the first free
/// slot from `hashCode mod slots` on; iteration walks the slots in a circle from a start
/// slot and in a direction that both come from the JVM's salt (`SALT32L`, 32 random bits per
/// JVM start: start = `salt * slots >> 32`, upwards when the salt is even).
fn map_of_order(keys: &[&'static str], salt: u32) -> Vec<&'static str> {
    let slots = 2 * keys.len();
    let mut table: Vec<Option<&'static str>> = vec![None; slots];
    for &k in keys {
        let mut i = usize::try_from(java_hash(k).rem_euclid(slots as i32)).unwrap_or(0);
        while table[i].is_some() {
            i = (i + 1) % slots;
        }
        table[i] = Some(k);
    }
    let start = usize::try_from((u64::from(salt) * slots as u64) >> 32).unwrap_or(0);
    let upwards = salt & 1 == 0;
    (1..=slots)
        .map(|step| {
            if upwards {
                (start + step) % slots
            } else {
                (start + slots - step) % slots
            }
        })
        .filter_map(|i| table[i])
        .collect()
}

/// 32 random bits drawn once per process (vanilla: once per JVM start).
fn process_salt() -> u32 {
    use std::hash::BuildHasher;
    static SALT: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *SALT.get_or_init(|| {
        let h = std::collections::hash_map::RandomState::new().hash_one(std::process::id());
        // The high half of a SipHash output is as random as the low one.
        (h >> 32) as u32
    })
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

/// Why a pack was not fetched.
#[derive(Debug)]
pub(crate) struct FetchError {
    pub(crate) reason: String,
    /// The version's client does not notice and reports the pack as loaded
    /// ([`ignores_error_answers`]).
    pub(crate) unnoticed: bool,
}

impl From<String> for FetchError {
    fn from(reason: String) -> Self {
        Self {
            reason,
            unnoticed: false,
        }
    }
}

impl From<&str> for FetchError {
    fn from(reason: &str) -> Self {
        reason.to_owned().into()
    }
}

/// A batch's outcome, per offer in order.
#[derive(Debug)]
pub(crate) struct BatchResult {
    pub(crate) batch: Vec<u32>,
    pub(crate) results: Vec<(u32, Result<Fetched, FetchError>)>,
}

/// What every download of a session needs.
#[derive(Debug)]
pub(crate) struct DownloadCtx {
    pub(crate) config: PackDownload,
    pub(crate) connector: Connector,
    pub(crate) version: GameVersion,
    pub(crate) headers: Vec<(&'static str, String)>,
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
        }
    }
}

/// One pack's download future.
type FetchFuture = std::pin::Pin<Box<dyn Future<Output = Result<Fetched, FetchError>> + Send>>;

/// A running batch: its packs one after another, each its own future so a pack the server
/// no longer wants can be dropped ([`Batch::cancel`]) without holding up the rest. The state
/// lives here, so [`Batch::run`] may be dropped and called again.
pub(crate) struct Batch {
    jobs: std::collections::VecDeque<Job>,
    batch: Vec<u32>,
    results: Vec<(u32, Result<Fetched, FetchError>)>,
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
                        Err(_) => Err("timed out".into()),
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
/// machines by overlay VPNs), the IETF protocol assignments `192.0.0.0/24`, the benchmarking
/// net `198.18.0.0/15`, IPv6 site-local `fec0::/10`, the local-use NAT64 prefix
/// `64:ff9b:1::/48` (which may translate to private IPv4; the well-known `64:ff9b::/96` may
/// not), and the IPv4-mapped and IPv4-compatible IPv6 forms of every refused IPv4 address.
fn local_for_download(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    fn v4(a: Ipv4Addr) -> bool {
        let [o0, o1, o2, _] = a.octets();
        o0 == 0
            || a.is_loopback()
            || a.is_private()
            || a.is_link_local()
            || (o0 == 100 && o1 & 0xC0 == 64)
            || (o0 == 192 && o1 == 0 && o2 == 0)
            || (o0 == 198 && o1 & 0xFE == 18)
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
                || a.segments()[..3] == [0x64, 0xFF9B, 1]
        }
    }
}

/// Where a URL's connection goes.
fn target_of(url: &url::Url) -> Option<TargetAddr> {
    let port = url.port_or_known_default()?;
    let host = url.host_str()?;
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    TargetAddr::new(host, port).ok()
}

/// Opens the connection for `url`: through the connector's SOCKS5 proxy with the host name
/// (the proxy resolves it), or directly ([`direct`]); TLS on top for `https`.
async fn open(
    ctx: &DownloadCtx,
    url: &url::Url,
    target: &TargetAddr,
    via_proxy: bool,
) -> Result<Box<dyn http::Io>, String> {
    let limit = ctx.config.connect_timeout;
    let tcp = if via_proxy {
        tokio::time::timeout(limit, ctx.connector.connect(target))
            .await
            .map_err(|_| format!("connecting to {target} timed out"))?
            .map_err(|e| e.to_string())?
    } else {
        direct(ctx, target).await?
    };
    if url.scheme() != "https" {
        return Ok(Box::new(tcp));
    }
    let host = match target {
        TargetAddr::Domain(host, _) => host.clone(),
        TargetAddr::Ip(addr) => addr.ip().to_string(),
    };
    let name = rustls::pki_types::ServerName::try_from(host)
        .map_err(|e| format!("TLS server name: {e}"))?;
    let tls = tokio::time::timeout(limit, http::tls().connect(name, tcp))
        .await
        .map_err(|_| "the TLS handshake timed out".to_owned())?
        .map_err(|e| format!("TLS: {e}"))?;
    Ok(Box::new(tls))
}

/// A direct connection: a host name is resolved with the connector's resolver, the download
/// is refused when any of its addresses is local (unless `allow_local`), and the connection
/// goes to the checked addresses, in order, so a second lookup can never swap in another one.
async fn direct(ctx: &DownloadCtx, target: &TargetAddr) -> Result<tokio::net::TcpStream, String> {
    let limit = ctx.config.connect_timeout;
    let addrs = match target {
        TargetAddr::Ip(addr) => vec![*addr],
        TargetAddr::Domain(host, port) => {
            let lookup = ctx.connector.resolver().resolve(host, *port);
            let addrs = tokio::time::timeout(limit, lookup)
                .await
                .map_err(|_| format!("resolving {host} timed out"))?
                .map_err(|e| format!("could not resolve {host}: {e}"))?;
            if !ctx.config.allow_local
                && let Some(local) = addrs.iter().find(|a| local_for_download(a.ip()))
            {
                return Err(format!(
                    "{host} resolves to {}, a local host (PackDownload::allow_local is off)",
                    local.ip()
                ));
            }
            addrs
        }
    };
    let mut last = format!("{target} resolved to no addresses");
    for addr in addrs {
        match tokio::time::timeout(limit, tokio::net::TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last = format!("could not connect to {addr}: {e}"),
            Err(_) => last = format!("connecting to {addr} timed out"),
        }
    }
    Err(last)
}

/// One pack: request (following redirects), size cap, SHA-1, optional save.
async fn fetch(ctx: &DownloadCtx, job: &Job) -> Result<Fetched, FetchError> {
    // 1.8 has no URL check: its download fails before there is a connection to ask for an
    // error page, and ends as if it had worked. (1.12+ never gets here with such a URL.)
    let unusable = |reason| FetchError {
        reason,
        unnoticed: ctx.version == GameVersion::V1_8_9,
    };
    let mut url = url::Url::parse(&job.url).map_err(|e| unusable(format!("bad URL: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(unusable(format!("unsupported protocol {}", url.scheme())));
    }
    let mut target = target_of(&url).ok_or("URL without a host")?;
    if refused(&ctx.config, &target) {
        return Err(format!("{target} is a local host (PackDownload::allow_local is off)").into());
    }
    let via_proxy = ctx
        .connector
        .plan(&target)
        .ok_or("the proxy policy needs a proxy for this host and none is set")?;
    let mut runtime: http::Runtime<'_> = runtime(ctx.version);
    // Only where the runtime writes its own `User-Agent` (Java 8: the game sets none).
    if let Some(agent) = ctx.config.java8_agent.as_deref()
        && runtime == http::JAVA_8
    {
        runtime.agent = agent;
    }
    // `HttpURLConnection` sends the first request and up to 19 redirected ones, never across
    // protocols; a redirect to a local host is refused like the first URL, one to a host the
    // proxy policy routes differently too, so the route never changes. Every request opens its
    // own connection (and its own lookup and local check on a direct route).
    let mut requests = 0;
    let mut resp = loop {
        requests += 1;
        let head = http::request_head(&url, &ctx.headers, runtime)?;
        let mut io = open(ctx, &url, &target, via_proxy).await?;
        io.write_all(&head).await.map_err(|e| e.to_string())?;
        io.flush().await.map_err(|e| e.to_string())?;
        let resp = http::read_response(io).await?;
        let Some(location) = resp
            .location
            .as_deref()
            .filter(|_| http::is_redirect(resp.status))
        else {
            break resp;
        };
        if requests >= 20 {
            return Err("too many redirects".into());
        }
        let next = url
            .join(location)
            .map_err(|e| format!("bad redirect: {e}"))?;
        if next.scheme() != url.scheme() {
            return Err(FetchError {
                reason: "redirect to another protocol".to_owned(),
                unnoticed: ignores_error_answers(ctx.version),
            });
        }
        let next_target = target_of(&next).ok_or("redirect without a host")?;
        if refused(&ctx.config, &next_target) {
            return Err("redirect to a local host".into());
        }
        if ctx.connector.plan(&next_target) != Some(via_proxy) {
            return Err("redirect to a host on another route".into());
        }
        url = next;
        target = next_target;
    };
    if !(200..300).contains(&resp.status) {
        return Err(FetchError {
            reason: format!("HTTP {}", resp.status),
            unnoticed: ignores_error_answers(ctx.version),
        });
    }
    let max = ctx
        .config
        .max_size
        .unwrap_or_else(|| vanilla_max_size(ctx.version));
    if let Some(len) = resp.length
        && len > max
    {
        return Err(format!("size {len} over the limit {max}").into());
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
    while let Some(chunk) = resp.body.chunk().await? {
        size += chunk.len() as u64;
        if size > max {
            return Err(format!("body over the limit {max}").into());
        }
        hasher.update(chunk);
        if let Some((f, _)) = &mut file {
            f.write_all(chunk).await.map_err(|e| e.to_string())?;
        }
    }
    let sha1: [u8; 20] = hasher.finalize().into();
    if verifies_hash(ctx.version)
        && let Some(want) = job.hash
        && want != sha1
    {
        return Err("hash mismatch".into());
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

mod http;

#[cfg(test)]
mod tests;
