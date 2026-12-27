//! Player skins and capes.
//!
//! A player's skin comes from the `textures` property of its profile (base64 JSON:
//! `textures.SKIN.url`, `SKIN.metadata.model == "slim"`, `textures.CAPE.url`) or from a player
//! skull's `Owner.Properties`. The page never fetches the texture host itself: this store downloads
//! each PNG once (allowed hosts only, no redirects, a timeout and a 64 KiB cap, a 64×64 / 64×32
//! PNG), keeps it in a small LRU by URL and serves it as `skins/<sha>.png` (content-addressed, so
//! the page may cache it for good). Downloads run on one background thread; [`SkinStore::ready`]
//! answers at once.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use ghast_client::connect::Socks5Proxy;
use sha2::Digest as _;

/// Textures of a profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Textures {
    pub skin: Option<String>,
    pub slim: bool,
    pub cape: Option<String>,
}

/// `textures.SKIN` / `CAPE` of a `textures` property value (base64 JSON).
#[must_use]
pub fn parse_textures(value: &str) -> Option<Textures> {
    if value.is_empty() || value.len() > 16384 {
        return None;
    }
    let raw = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(value.trim()))
        .ok()?;
    let j: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let t = j.get("textures")?.as_object()?;
    let url = |k: &str| {
        t.get(k)
            .and_then(|x| x.get("url"))
            .and_then(|u| u.as_str())
            .filter(|u| !u.is_empty())
            .map(str::to_string)
    };
    let slim = t
        .get("SKIN")
        .and_then(|s| s.get("metadata"))
        .and_then(|m| m.get("model"))
        .and_then(|m| m.as_str())
        == Some("slim");
    Some(Textures {
        skin: url("SKIN"),
        slim,
        cape: url("CAPE"),
    })
}

/// Vanilla's default skin for a profile without textures: Alex when `UUID.hashCode()` is odd
/// (the xor of the low bits of the four 32-bit words).
#[must_use]
pub fn slim_by_uuid(uuid: u128) -> bool {
    let words = [
        (uuid >> 96) as u32,
        (uuid >> 64) as u32,
        (uuid >> 32) as u32,
        uuid as u32,
    ];
    words.iter().fold(0, |b, w| b ^ (w & 1)) == 1
}

/// Hosts a texture URL may point at.
pub const TEXTURE_HOSTS: &[&str] = &["textures.minecraft.net"];

/// A texture URL we may download: http(s), an allowed host, a plain path, no query.
#[must_use]
pub fn texture_url_ok(raw: &str, hosts: &[String]) -> bool {
    if raw.len() > 300 {
        return false;
    }
    let rest = if let Some(r) = raw.strip_prefix("http://") {
        r
    } else if let Some(r) = raw.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => return false,
    };
    if host.contains('@') || !hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
        return false;
    }
    path.len() >= 2
        && path.len() <= 201
        && !path.contains("..")
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'/'))
}

/// Width and height from a PNG's IHDR.
#[must_use]
#[cfg(feature = "download")]
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    const SIG: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    if b.len() < 33 || b[..8] != SIG || &b[12..16] != b"IHDR" {
        return None;
    }
    Some((
        u32::from_be_bytes(b[16..20].try_into().ok()?),
        u32::from_be_bytes(b[20..24].try_into().ok()?),
    ))
}

/// Skins are 64×64 or 64×32; capes 64×32.
#[must_use]
#[cfg(feature = "download")]
pub fn skin_size_ok(size: Option<(u32, u32)>, cape: bool) -> bool {
    matches!(size, Some((64, 32))) || (!cape && matches!(size, Some((64, 64))))
}

/// Largest PNG accepted.
#[cfg(feature = "download")]
pub const MAX_SKIN_BYTES: usize = 64 * 1024;

/// Pictures kept: more than can be in use at once. A full player list has a hundred faces, and there
/// are the skins and capes of everybody around and the heads on walls and in chests. One that has to
/// go while it is shown is downloaded again and pushes out the next.
const MAX_SKINS: usize = 512;

#[derive(Default)]
struct Inner {
    /// url → served path, and when it was last used, in uses.
    by_url: HashMap<String, (String, u64)>,
    uses: u64,
    files: HashMap<String, Arc<[u8]>>,
    pending: HashSet<String>,
    failed: HashMap<String, Instant>,
    /// url, whether it is a cape, what to download it through.
    queue: VecDeque<(String, bool, Option<Socks5Proxy>)>,
    worker: bool,
}

/// Downloaded skins, shared by every viewer of the process.
pub struct SkinStore {
    inner: Mutex<Inner>,
    hosts: Vec<String>,
    max: usize,
    retry: Duration,
    #[cfg_attr(not(feature = "download"), allow(dead_code))]
    timeout: Duration,
}

impl Default for SkinStore {
    fn default() -> Self {
        SkinStore::new(TEXTURE_HOSTS.iter().map(|h| (*h).to_string()).collect())
    }
}

impl SkinStore {
    /// A store downloading from `hosts`.
    #[must_use]
    pub fn new(hosts: Vec<String>) -> Self {
        SkinStore {
            inner: Mutex::new(Inner::default()),
            hosts,
            max: MAX_SKINS,
            retry: Duration::from_secs(600),
            timeout: Duration::from_secs(5),
        }
    }

    /// How often a picture was asked for.
    #[cfg(test)]
    pub(crate) fn uses(&self) -> u64 {
        self.lock().uses
    }

    /// Tries a failed download again after this long.
    #[cfg(all(test, feature = "download"))]
    pub(crate) fn retry_after(mut self, d: Duration) -> Self {
        self.retry = d;
        self
    }

    /// The process-wide store.
    pub fn global() -> &'static Arc<SkinStore> {
        static STORE: std::sync::OnceLock<Arc<SkinStore>> = std::sync::OnceLock::new();
        STORE.get_or_init(|| Arc::new(SkinStore::default()))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Files kept.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().files.len()
    }

    /// No files kept.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The served path of a downloaded texture (marks it used), `None` when not (yet) here.
    pub fn ready(&self, url: &str) -> Option<String> {
        let mut g = self.lock();
        g.uses += 1;
        let now = g.uses;
        let (path, used) = g.by_url.get_mut(url)?;
        *used = now;
        Some(path.clone())
    }

    /// Whether a download of `url` is queued or running.
    #[must_use]
    pub fn loading(&self, url: &str) -> bool {
        self.lock().pending.contains(url)
    }

    /// [`SkinStore::load_via`]; also `true` when the download failed a short while ago: whoever
    /// shows it waits until it [may be tried again](Self::may_retry).
    pub(crate) fn wait_for(self: &Arc<Self>, url: &str, proxy: Option<&Socks5Proxy>) -> bool {
        self.load_via(url, false, proxy) || self.lock().failed.contains_key(url)
    }

    /// Whether [`SkinStore::load`] would try a download that failed again.
    pub(crate) fn may_retry(&self, url: &str) -> bool {
        (self.lock().failed.get(url)).is_none_or(|t| t.elapsed() >= self.retry)
    }

    /// The PNG behind a served path (`skins/<32 hex>.png`).
    #[must_use]
    pub fn file(&self, path: &str) -> Option<Arc<[u8]>> {
        let name = path.strip_prefix("skins/")?.strip_suffix(".png")?;
        if name.len() != 32 || !name.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        self.lock().files.get(path).cloned()
    }

    /// Starts downloading `url` unless it is here, queued, invalid or failed recently.
    /// Returns whether a result may still come (poll [`SkinStore::ready`]).
    pub fn load(self: &Arc<Self>, url: &str, cape: bool) -> bool {
        self.load_via(url, cape, None)
    }

    /// [`SkinStore::load`] through `proxy`: the download it starts, not one already on its way.
    pub(crate) fn load_via(
        self: &Arc<Self>,
        url: &str,
        cape: bool,
        proxy: Option<&Socks5Proxy>,
    ) -> bool {
        if !texture_url_ok(url, &self.hosts) {
            return false;
        }
        let mut g = self.lock();
        if g.by_url.contains_key(url) || g.pending.contains(url) {
            return true;
        }
        if g.failed.get(url).is_some_and(|t| t.elapsed() < self.retry) {
            return false;
        }
        if !cfg!(feature = "download") {
            return false;
        }
        g.pending.insert(url.to_string());
        g.queue.push_back((url.to_string(), cape, proxy.cloned()));
        if !g.worker {
            g.worker = true;
            let me = Arc::clone(self);
            let spawned = std::thread::Builder::new()
                .name("viewer-skins".into())
                .spawn(move || me.work());
            if spawned.is_err() {
                g.worker = false;
                g.pending.clear();
                g.queue.clear();
                return false;
            }
        }
        true
    }

    /// Stores a validated PNG under its content hash; returns the served path.
    pub fn put(&self, url: &str, png: Vec<u8>) -> String {
        let hash = sha2::Sha256::digest(&png);
        let hex: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
        let path = format!("skins/{hex}.png");
        let mut g = self.lock();
        g.uses += 1;
        let now = g.uses;
        g.by_url.insert(url.to_string(), (path.clone(), now));
        g.files.insert(path.clone(), png.into());
        while g.by_url.len() > self.max {
            // (looked for once per download at most; `ready` runs for every player in every tick)
            let oldest = g.by_url.iter().min_by_key(|(_, (_, used))| *used);
            let Some(old) = oldest.map(|(url, _)| url.clone()) else {
                break;
            };
            if let Some((p, _)) = g.by_url.remove(&old)
                && !g.by_url.values().any(|(v, _)| *v == p)
            {
                g.files.remove(&p);
            }
        }
        path
    }

    fn work(self: Arc<Self>) {
        loop {
            let next = {
                let mut g = self.lock();
                match g.queue.pop_front() {
                    Some(n) => n,
                    None => {
                        g.worker = false;
                        return;
                    }
                }
            };
            let (url, cape, proxy) = next;
            let got = self.download(&url, cape, proxy.as_ref());
            match got {
                Ok(png) => {
                    self.put(&url, png);
                    let mut g = self.lock();
                    g.failed.remove(&url);
                    g.pending.remove(&url);
                }
                Err(e) => {
                    log::debug!("[viewer] skin {url}: {e}");
                    let mut g = self.lock();
                    if g.failed.len() > 512 {
                        g.failed.clear();
                    }
                    g.failed.insert(url.clone(), Instant::now());
                    g.pending.remove(&url);
                }
            }
        }
    }

    #[cfg(feature = "download")]
    fn download(
        &self,
        url: &str,
        cape: bool,
        proxy: Option<&Socks5Proxy>,
    ) -> Result<Vec<u8>, String> {
        use std::io::Read as _;
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(self.timeout))
            .max_redirects(0);
        let agent = crate::download::agent(config, proxy)?;
        let res = agent.get(url).call().map_err(|e| e.to_string())?;
        let mut body = Vec::new();
        res.into_body()
            .into_reader()
            .take(MAX_SKIN_BYTES as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
        if body.len() > MAX_SKIN_BYTES {
            return Err("too big".into());
        }
        if !skin_size_ok(png_size(&body), cape) {
            return Err("not a skin png".into());
        }
        Ok(body)
    }

    #[cfg(not(feature = "download"))]
    fn download(
        &self,
        _url: &str,
        _cape: bool,
        _proxy: Option<&Socks5Proxy>,
    ) -> Result<Vec<u8>, String> {
        Err("built without the download feature".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textures_are_parsed() {
        let json = r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/abc","metadata":{"model":"slim"}},"CAPE":{"url":"http://textures.minecraft.net/texture/def"}}}"#;
        let b64 = base64::engine::general_purpose::STANDARD.encode(json);
        let t = parse_textures(&b64).unwrap();
        assert!(t.slim);
        assert_eq!(
            t.skin.as_deref(),
            Some("http://textures.minecraft.net/texture/abc")
        );
        assert_eq!(
            t.cape.as_deref(),
            Some("http://textures.minecraft.net/texture/def")
        );
        assert!(parse_textures("not base64!").is_none());
    }

    #[test]
    fn urls_are_checked() {
        let hosts: Vec<String> = TEXTURE_HOSTS.iter().map(|h| (*h).to_string()).collect();
        assert!(texture_url_ok(
            "http://textures.minecraft.net/texture/abc123",
            &hosts
        ));
        assert!(!texture_url_ok("http://evil.example/texture/abc", &hosts));
        assert!(!texture_url_ok(
            "http://u@textures.minecraft.net/texture/abc",
            &hosts
        ));
        assert!(!texture_url_ok(
            "http://textures.minecraft.net/a?b=c",
            &hosts
        ));
        assert!(!texture_url_ok(
            "http://textures.minecraft.net/../x",
            &hosts
        ));
        assert!(!texture_url_ok("file:///etc/passwd", &hosts));
    }

    #[test]
    fn default_skin_parity() {
        // the four words' low bits: 1 ^ 0 ^ 0 ^ 0 = 1 → slim
        assert!(slim_by_uuid(1u128 << 96));
        assert!(!slim_by_uuid((1u128 << 96) | 1));
    }

    #[test]
    fn store_serves_by_content_hash() {
        let s = SkinStore::default();
        let p = s.put("http://textures.minecraft.net/texture/a", vec![1, 2, 3]);
        assert!(p.starts_with("skins/") && p.len() == "skins/".len() + 32 + 4);
        assert_eq!(
            s.ready("http://textures.minecraft.net/texture/a"),
            Some(p.clone())
        );
        assert_eq!(s.file(&p).as_deref(), Some(&[1u8, 2, 3][..]));
        assert!(s.file("skins/../x.png").is_none());
    }

    /// Whoever shows a picture that did not come waits for it, and asks again after a while.
    #[cfg(feature = "download")]
    #[test]
    fn a_failed_download_is_waited_for() {
        let (host, url) = ("127.0.0.1:1", "http://127.0.0.1:1/texture/a");
        let asked = |retry: u64| {
            let s = SkinStore::new(vec![host.into()]).retry_after(Duration::from_secs(retry));
            let s = Arc::new(s);
            assert!(s.wait_for(url, None));
            let end = Instant::now() + Duration::from_secs(20);
            while s.loading(url) {
                assert!(Instant::now() < end, "still loading");
                std::thread::sleep(Duration::from_millis(10));
            }
            s
        };
        let s = asked(3600);
        assert!(!s.may_retry(url) && !s.load(url, false));
        assert!(s.wait_for(url, None));
        assert!(!s.wait_for("http://elsewhere/texture/a", None));
        assert!(asked(0).may_retry(url));
    }

    /// What is shown at once on a full server stays, and what was not used for the longest time
    /// goes first.
    #[test]
    fn a_full_server_fits() {
        let s = SkinStore::default();
        let url = |i: u32| format!("http://textures.minecraft.net/texture/{i}");
        let put = |i: u32| s.put(&url(i), i.to_be_bytes().to_vec());
        for i in 0..400 {
            put(i);
        }
        assert!((0..400).all(|i| s.ready(&url(i)).is_some()));
        // the first hundred are looked at all the time, a thousand others come and go
        for i in 1000..2000 {
            let path = put(i);
            assert!(s.file(&path).is_some(), "{i}: the newest");
            assert!((0..100).all(|i| s.ready(&url(i)).is_some()), "{i}");
        }
        assert!(s.len() <= MAX_SKINS, "{} kept", s.len());
        assert!(s.ready(&url(399)).is_none() && s.ready(&url(1000)).is_none());
    }
}
