//! Where client jars and the files built from them live. All bots of a machine may share the folder:
//!
//! ```text
//! <cache>/jars/<id>.jar        client jars from Mojang
//! <cache>/built/<id>/<key>/    a data set: its files, gzipped, and `files`, their checksums
//! <cache>/<id>.lock            locked while a jar is fetched or a set is built
//! ```
//!
//! A set is served from disk: a bot process keeps only the list of its files in memory.

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, TryLockError};
use std::io::{Error, ErrorKind, Read as _, Result};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ghast_client::connect::Socks5Proxy;
use sha1::Digest as _;

use super::data::{FORMAT, Manifest};
use super::jar;
use super::versions::AssetVersion;

/// Bumped when the output of the builder changes: older builds are not used then.
const BUILDER: u32 = 7;
/// Builds nobody started with for this long are removed.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// Unfinished builds older than this are what a killed process left.
const UNFINISHED: Duration = Duration::from_secs(3600);
/// After a failure (no network, …) the next attempt waits this long.
const RETRY: Duration = Duration::from_secs(20);
/// The list of a set's files, written last.
const LIST: &str = "files";
const MANIFEST: &str = "manifest";

/// One file a builder made: `<what>.<ext>`, named `what` in the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub what: &'static str,
    pub ext: &'static str,
    pub body: Vec<u8>,
}

/// Makes the files of a version's data set from a client jar.
pub type Builder = fn(&Path, &'static AssetVersion) -> Result<Vec<Built>>;

/// The places to look for jars and builds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Places {
    cache: PathBuf,
    jar: Option<PathBuf>,
    jar_dir: Option<PathBuf>,
}

/// Client jars and the data sets built from them.
#[derive(Debug, Clone)]
pub struct AssetStore {
    places: Places,
    proxy: Option<Socks5Proxy>,
}

/// A client jar on disk and its checksum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jar {
    pub path: PathBuf,
    pub sha1: String,
}

#[derive(Default)]
enum Slot {
    #[default]
    Empty,
    Ready(Arc<AssetSet>),
    Failed(Instant, String),
}

type Slots = HashMap<(Places, &'static str), Arc<Mutex<Slot>>>;

/// What this process has open, one slot per place and version: a build of one version does not
/// hold up the files of another.
static OPEN: LazyLock<Mutex<Slots>> = LazyLock::new(Mutex::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AssetStore {
    /// Jars and builds in `cache`.
    #[must_use]
    pub fn new(cache: impl Into<PathBuf>) -> Self {
        let places = Places {
            cache: cache.into(),
            jar: None,
            jar_dir: None,
        };
        AssetStore {
            places,
            proxy: None,
        }
    }

    /// The store a viewer is configured with.
    pub(crate) fn of(v: &crate::Viewer) -> Self {
        let cfg = v.config();
        AssetStore::new(&cfg.cache_dir)
            .jar_file(cfg.client_jar.clone())
            .jar_dir(cfg.client_jar_dir.clone())
            .proxy(v.download_proxy().cloned())
    }

    /// Uses this jar for the version it is of.
    #[must_use]
    pub fn jar_file(mut self, jar: Option<PathBuf>) -> Self {
        self.places.jar = jar;
        self
    }

    /// Looks for jars in this folder first.
    #[must_use]
    pub fn jar_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.places.jar_dir = dir;
        self
    }

    /// Downloads through `proxy`.
    #[must_use]
    pub(crate) fn proxy(mut self, proxy: Option<Socks5Proxy>) -> Self {
        self.proxy = proxy;
        self
    }

    /// The folder of the builds.
    pub(super) fn built(&self) -> PathBuf {
        self.places.cache.join("built")
    }

    /// The client jar of `v`: configured, cached, or else downloaded. Blocks.
    pub fn jar(&self, v: &'static AssetVersion) -> Result<Jar> {
        if let Some(j) = self.configured(v)? {
            return Ok(j);
        }
        match self.cached(v)? {
            Some(j) => Ok(j),
            None => self.fetch(v, &self.lock(v)?),
        }
    }

    /// The jar the configuration names for `v`.
    fn configured(&self, v: &'static AssetVersion) -> Result<Option<Jar>> {
        let fits = |path: PathBuf| -> Result<Option<Jar>> {
            let sha1 = jar::sha1_file(&path)
                .map_err(|e| Error::new(e.kind(), format!("{}: {e}", path.display())))?;
            match jar::identify(&path, &sha1) {
                Ok(is) if is != v => return Ok(None),
                Ok(_) if sha1 != v.sha1 => log::warn!(
                    "[viewer] {}: SHA-1 {sha1} is not the {} client jar's; using it anyway",
                    path.display(),
                    v.id
                ),
                Ok(_) => {}
                Err(e) => {
                    log::warn!("[viewer] {}: {e}", path.display());
                    return Ok(None);
                }
            }
            Ok(Some(Jar { path, sha1 }))
        };
        if let Some(jar) = &self.places.jar
            && let Some(j) = fits(jar.clone())?
        {
            return Ok(Some(j));
        }
        let Some(dir) = &self.places.jar_dir else {
            return Ok(None);
        };
        // plain files, or the launcher's `versions` folder
        for id in std::iter::once(v.id).chain(v.patches.iter().rev().copied()) {
            let file = format!("{id}.jar");
            for path in [
                dir.join(&file),
                dir.join(format!("client-{file}")),
                dir.join(id).join(&file),
            ] {
                if path.is_file()
                    && let Some(j) = fits(path)?
                {
                    return Ok(Some(j));
                }
            }
        }
        Ok(None)
    }

    /// A whole jar of `v` in the cache (also where releases up to 0.9.2 put it).
    fn cached(&self, v: &AssetVersion) -> Result<Option<Jar>> {
        let old = self.places.cache.join(format!("client-{}.jar", v.id));
        for path in [self.jar_path(v), old] {
            if path.is_file() && jar::sha1_file(&path)? == v.sha1 {
                let sha1 = v.sha1.to_string();
                return Ok(Some(Jar { path, sha1 }));
            }
        }
        Ok(None)
    }

    fn jar_path(&self, v: &AssetVersion) -> PathBuf {
        self.places.cache.join("jars").join(format!("{}.jar", v.id))
    }

    /// Downloads the jar of `v`, unless another process just did. A failure leaves no folder behind.
    fn fetch(&self, v: &AssetVersion, lock: &Lock) -> Result<Jar> {
        if let Some(j) = self.cached(v)? {
            return Ok(j);
        }
        let path = self.jar_path(v);
        let dir = self.places.cache.join("jars");
        std::fs::create_dir_all(&dir)?;
        if let Err(e) = jar::download(v, &path, self.proxy.as_ref()) {
            let _ = std::fs::remove_dir(&dir);
            lock.remove();
            return Err(e);
        }
        let sha1 = v.sha1.to_string();
        Ok(Jar { path, sha1 })
    }

    /// Waits until no other bot fetches or builds `v`.
    fn lock(&self, v: &AssetVersion) -> Result<Lock> {
        std::fs::create_dir_all(&self.places.cache)?;
        let path = self.places.cache.join(format!("{}.lock", v.id));
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                log::info!(
                    "[viewer] waiting for another bot that builds the {} assets",
                    v.id
                );
                file.lock()?;
            }
            // a file system without locks: at worst something is done twice
            Err(TryLockError::Error(e)) => log::debug!("[viewer] {}: {e}", path.display()),
        }
        Ok(Lock { path, _file: file })
    }

    /// The data set of `v`, built when there is none yet. Blocks: a first download and build takes
    /// its time.
    pub fn get(&self, v: &'static AssetVersion) -> Result<Arc<AssetSet>> {
        self.get_with(v, super::build::build)
    }

    /// Reads a file of the data set of `v` by the name it has below `v2/` (`None`: there is none of
    /// that name). Blocks like [`get`](Self::get).
    pub fn file(&self, v: &'static AssetVersion, name: &str) -> Result<Option<Stored>> {
        self.file_with(v, name, super::build::build)
    }

    /// [`get`](Self::get) with another builder.
    pub fn get_with(&self, v: &'static AssetVersion, build: Builder) -> Result<Arc<AssetSet>> {
        let slot = Arc::clone(lock(&OPEN).entry((self.places.clone(), v.id)).or_default());
        let mut slot = lock(&slot);
        match &*slot {
            Slot::Ready(set) => return Ok(Arc::clone(set)),
            Slot::Failed(at, e) if at.elapsed() < RETRY => return Err(Error::other(e.clone())),
            _ => {}
        }
        let set = self.load(v, build).map(Arc::new);
        *slot = match &set {
            Ok(set) => Slot::Ready(Arc::clone(set)),
            Err(e) => {
                log::warn!("[viewer] no {} assets: {e}", v.id);
                Slot::Failed(Instant::now(), e.to_string())
            }
        };
        set
    }

    /// [`file`](Self::file) with another builder. A set somebody removed from the disk is built again.
    pub fn file_with(
        &self,
        v: &'static AssetVersion,
        name: &str,
        build: Builder,
    ) -> Result<Option<Stored>> {
        for _ in 0..2 {
            let set = self.get_with(v, build)?;
            match set.read(name) {
                Some(Err(e)) if e.kind() == ErrorKind::NotFound => {
                    lock(&OPEN).remove(&(self.places.clone(), v.id));
                }
                r => return r.transpose(),
            }
        }
        Err(ErrorKind::NotFound.into())
    }

    fn load(&self, v: &'static AssetVersion, build: Builder) -> Result<AssetSet> {
        let configured = self.configured(v)?;
        let dir = self.built().join(v.id);
        let open = |sha1: &str| AssetSet::open(&dir.join(key(sha1)), v);
        // (a set of the known jar does not need the jar any more)
        if let Some(set) = open(configured.as_ref().map_or(v.sha1, |j| &j.sha1)) {
            return Ok(set);
        }
        let guard = self.lock(v)?;
        let (jar, from) = match configured {
            Some(j) => (j, v),
            None => match self.fetch(v, &guard) {
                Ok(j) => (j, v),
                Err(e) => {
                    let near = self.relative(v)?.ok_or(e)?;
                    log::warn!(
                        "[viewer] no {} client jar: drawing with the {} one",
                        v.id,
                        near.1.id
                    );
                    near
                }
            },
        };
        if let Some(set) = open(&jar.sha1) {
            return Ok(set);
        }
        let t0 = Instant::now();
        let files = build(&jar.path, v)?;
        let set = AssetSet::write(&dir, &key(&jar.sha1), v, from, files)?;
        clean(&dir, &set.dir);
        log::info!(
            "[viewer] built the {} assets in {} ms",
            v.id,
            t0.elapsed().as_millis()
        );
        Ok(set)
    }

    /// Without the version's own jar: the nearest one of its family that is on this machine.
    fn relative(&self, v: &'static AssetVersion) -> Result<Option<(Jar, &'static AssetVersion)>> {
        let at = |v| AssetVersion::ALL.iter().position(|w| *w == v).unwrap_or(0);
        let mut near: Vec<&'static AssetVersion> = AssetVersion::ALL
            .into_iter()
            .filter(|w| w.family == v.family && *w != v)
            .collect();
        near.sort_by_key(|w| at(*w).abs_diff(at(v)));
        for w in near {
            let j = match self.configured(w)? {
                Some(j) => Some(j),
                None => self.cached(w)?,
            };
            if let Some(j) = j {
                return Ok(Some((j, w)));
            }
        }
        Ok(None)
    }
}

/// Held while a jar is fetched or a set is built; ends with the process at the latest.
#[derive(Debug)]
struct Lock {
    path: PathBuf,
    _file: File,
}

impl Lock {
    /// Removes the lock file, and the cache folder when nothing else is in it.
    fn remove(&self) {
        let _ = std::fs::remove_file(&self.path);
        if let Some(d) = self.path.parent() {
            let _ = std::fs::remove_dir(d);
        }
    }
}

/// The folder of a build: another jar, release or [`BUILDER`] is another build.
fn key(sha1: &str) -> String {
    let mut h = sha1::Sha1::new();
    h.update(sha1.as_bytes());
    h.update(env!("CARGO_PKG_VERSION").as_bytes());
    h.update([BUILDER.to_le_bytes(), FORMAT.to_le_bytes()].concat());
    jar::hex(&h.finalize()[..8])
}

/// Removes the builds of a version that no bot has started with for [`KEEP`], but not `current`.
fn clean(dir: &Path, current: &Path) {
    let age = |p: &Path| p.metadata().ok()?.modified().ok()?.elapsed().ok();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let old = match age(&path.join(LIST)) {
            Some(age) => age > KEEP,
            None => age(&path).is_some_and(|a| a > UNFINISHED),
        };
        if old && path != current {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// A file as it is stored: gzipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub content_type: &'static str,
    pub gzip: Vec<u8>,
}

impl Stored {
    /// The file itself.
    pub fn unpacked(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&self.gzip[..]).read_to_end(&mut out)?;
        Ok(out)
    }
}

/// A built data set on disk.
#[derive(Debug, PartialEq, Eq)]
pub struct AssetSet {
    dir: PathBuf,
    version: &'static str,
    /// The files below `v2/` but the manifest.
    names: Vec<String>,
}

impl AssetSet {
    /// Its file names below `v2/`, the manifest's left out.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Reads a file by its name below `v2/` (the manifest: `<id>.json`); `None`: not of this set.
    #[must_use]
    pub fn read(&self, name: &str) -> Option<Result<Stored>> {
        let file = if name.strip_suffix(".json") == Some(self.version) {
            MANIFEST
        } else {
            self.names.iter().find(|n| *n == name)?
        };
        let content_type = match name.rsplit('.').next() {
            Some("json") => "application/json; charset=utf-8",
            Some("png") => "image/png",
            _ => "application/octet-stream",
        };
        let gzip = std::fs::read(self.dir.join(format!("{file}.gz")));
        Some(gzip.map(|gzip| Stored { content_type, gzip }))
    }

    /// Opens a build when all of its files are whole, and notes that it is in use.
    fn open(dir: &Path, v: &AssetVersion) -> Option<AssetSet> {
        let list = std::fs::read_to_string(dir.join(LIST)).ok()?;
        let mut names = Vec::new();
        for line in list.lines() {
            let (sum, name) = line.split_once(' ')?;
            // (a power cut can leave files that are missing, empty or cut short)
            if jar::sha1_file(&dir.join(format!("{name}.gz"))).ok()? != sum {
                return None;
            }
            names.push(name.to_string());
        }
        // (the manifest is the last line: a list cut short does not have it)
        names.pop().filter(|n| n == MANIFEST)?;
        if let Ok(f) = File::options().append(true).open(dir.join(LIST)) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        Some(AssetSet {
            dir: dir.to_path_buf(),
            version: v.id,
            names,
        })
    }

    /// Writes a build of `v` from the jar of `from`.
    fn write(
        dir: &Path,
        key: &str,
        v: &AssetVersion,
        from: &AssetVersion,
        files: Vec<Built>,
    ) -> Result<AssetSet> {
        let tmp = dir.join(format!("{key}.{}.tmp", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)?;
        let (mut list, mut named) = (String::new(), BTreeMap::new());
        let mut put = |name: &str, body: &[u8]| -> Result<()> {
            let gz = super::gzip(body);
            std::fs::write(tmp.join(format!("{name}.gz")), &gz)?;
            list += &format!("{} {name}\n", jar::hex(&sha1::Sha1::digest(&gz)));
            Ok(())
        };
        for f in files {
            let hash = super::hash10(&f.body);
            let name = format!("{}-{}.{hash}.{}", f.what, v.id, f.ext);
            put(&name, &f.body)?;
            named.insert(f.what, name);
        }
        let manifest = Manifest {
            format: FORMAT,
            id: v.id,
            family: v.family.name(),
            jar: (from != v).then_some(from.id),
            files: named,
        };
        put(MANIFEST, &serde_json::to_vec(&manifest)?)?;
        std::fs::write(tmp.join(LIST), &list)?;
        let to = dir.join(key);
        let _ = std::fs::remove_dir_all(&to); // (damaged, or it would have been used)
        std::fs::rename(&tmp, &to)?;
        AssetSet::open(&to, v).ok_or_else(|| Error::other("a build that cannot be read back"))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::SystemTime;

    use super::super::jar::tests::{scratch, zip};
    use super::*;

    const V1_16_5: &AssetVersion = AssetVersion::ALL[2];
    const V26_3: &AssetVersion = AssetVersion::ALL[5];
    const V26_4: &AssetVersion = AssetVersion::ALL[6];

    /// A folder with client jars that say they are of these versions.
    fn jars(name: &str, ids: &[&str]) -> (PathBuf, AssetStore) {
        let dir = scratch(name);
        std::fs::create_dir_all(dir.join("jars")).unwrap();
        for id in ids {
            let json = format!(r#"{{"id":"{id}"}}"#);
            let jar = zip(&[("version.json", json.as_bytes())]);
            std::fs::write(dir.join("jars").join(format!("{id}.jar")), jar).unwrap();
        }
        let store = AssetStore::new(dir.join("cache")).jar_dir(Some(dir.join("jars")));
        (dir, store)
    }

    fn built(jar: &Path, v: &AssetVersion) -> Result<Vec<Built>> {
        let body = format!("{} from {}", v.id, jar.file_name().unwrap().display());
        Ok(vec![Built {
            what: "blocks",
            ext: "json",
            body: body.into_bytes(),
        }])
    }

    /// Opens the store as another process would.
    fn fresh(store: &AssetStore, v: &'static AssetVersion, b: Builder) -> Result<Arc<AssetSet>> {
        lock(&OPEN).remove(&(store.places.clone(), v.id));
        store.get_with(v, b)
    }

    fn json(store: &AssetStore, v: &'static AssetVersion) -> serde_json::Value {
        let name = format!("{}.json", v.id);
        let file = store.file_with(v, &name, built).unwrap().unwrap();
        serde_json::from_slice(&file.unpacked().unwrap()).unwrap()
    }

    #[test]
    fn versions_share_a_cache() {
        let (dir, store) = jars("store-share", &["1.16.5", "26.4"]);
        for v in [V1_16_5, V26_4, V1_16_5] {
            fresh(&store, v, built).unwrap();
        }
        let m = json(&store, V26_4);
        assert_eq!(
            (&m["id"], &m["family"]),
            (&"26.4.1".into(), &"modern".into())
        );
        assert!(m.get("jar").is_none(), "26.4 is its own jar");
        let name = m["files"]["blocks"].as_str().unwrap();
        assert_eq!(AssetVersion::of_file(name), Some(V26_4));
        let blocks = store.file_with(V26_4, name, built).unwrap().unwrap();
        assert_eq!(blocks.unpacked().unwrap(), b"26.4.1 from 26.4.jar");
        assert_eq!(blocks.content_type, "application/json; charset=utf-8");
        let other = json(&store, V1_16_5);
        assert_eq!(other["family"], "classic");
        let other = other["files"]["blocks"].as_str().unwrap();
        assert_eq!(store.file_with(V26_4, other, built).unwrap(), None);
        let no: Builder = |_, _| panic!("built twice");
        assert_eq!(fresh(&store, V26_4, no).unwrap().names(), [name]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_or_lost_build_is_made_again() {
        let (dir, store) = jars("store-damaged", &["26.4.1"]);
        let set = fresh(&store, V26_4, built).unwrap();
        let name = set.names()[0].clone();
        let read = || store.file_with(V26_4, &name, built).unwrap().unwrap();
        let want = read();
        for (file, body) in [
            (format!("{name}.gz"), &b""[..]),
            ("manifest.gz".into(), b"{"),
            (LIST.into(), b""),
            (LIST.into(), b"0"),
        ] {
            std::fs::write(set.dir.join(&file), body).unwrap();
            fresh(&store, V26_4, built).unwrap();
            assert_eq!(read(), want, "{file}");
        }
        // under a running bot
        std::fs::remove_dir_all(dir.join("cache")).unwrap();
        assert_eq!(read(), want);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_old_builds_of_the_same_version_go() {
        let (dir, store) = jars("store-clean", &["26.4.1"]);
        let at = |id: &str, name: &str, list: bool, age: Duration| {
            let d = dir.join("cache/built").join(id).join(name);
            std::fs::create_dir_all(&d).unwrap();
            let time = SystemTime::now() - age;
            let file = d.join(if list { LIST } else { "." });
            if list {
                std::fs::write(&file, "").unwrap();
                let f = File::options().append(true).open(&file).unwrap();
                f.set_modified(time).unwrap();
            } else if cfg!(unix) {
                File::open(&d).unwrap().set_modified(time).unwrap();
            }
            d
        };
        let (old, young) = (KEEP * 2, Duration::from_secs(60));
        let gone = [
            at("26.4.1", "aaaa", true, old),
            #[cfg(unix)] // (the test sets a folder's time through a `File`)
            at("26.4.1", "aaaa.1.tmp", false, UNFINISHED * 2),
        ];
        let stay = [
            at("26.4.1", "bbbb", true, young),
            at("26.4.1", "bbbb.1.tmp", false, young),
            at("26.3", "aaaa", true, old),
        ];
        fresh(&store, V26_4, built).unwrap();
        assert!(gone.iter().all(|d| !d.exists()));
        assert!(stay.iter().all(|d| d.exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Bots that start together: one builds, the others wait and use its files.
    #[test]
    fn one_bot_builds() {
        static BUILDS: AtomicUsize = AtomicUsize::new(0);
        let (dir, store) = jars("store-lock", &["26.4.1"]);
        let slow: Builder = |jar, v| {
            BUILDS.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(200));
            built(jar, v)
        };
        std::thread::scope(|s| {
            // (`load`: past the slots of this process, like a process of its own)
            let bots: Vec<_> = (0..4)
                .map(|_| s.spawn(|| store.load(V26_4, slow)))
                .collect();
            let sets: Vec<_> = bots
                .into_iter()
                .map(|b| b.join().unwrap().unwrap())
                .collect();
            assert!(sets.iter().all(|s| *s == sets[0]));
        });
        assert_eq!(BUILDS.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_configured_jar_is_for_its_own_version() {
        let (dir, store) = jars("store-config", &["26.3"]);
        let jar = dir.join("jars/26.3.jar");
        let store = store.jar_dir(None).jar_file(Some(jar.clone()));
        assert_eq!(store.configured(V26_3).unwrap().unwrap().path, jar);
        assert_eq!(store.configured(V26_4).unwrap(), None);
        // the launcher's folder
        let launcher = dir.join("versions/26.3");
        std::fs::create_dir_all(&launcher).unwrap();
        std::fs::rename(&jar, launcher.join("26.3.jar")).unwrap();
        let store = store.jar_file(None).jar_dir(Some(dir.join("versions")));
        let found = store.configured(V26_3).unwrap().unwrap();
        assert_eq!(found.path, launcher.join("26.3.jar"));
        assert!(store.jar_file(Some(jar)).configured(V26_3).is_err(), "gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No way to get the jar: the nearest relative stands in, and the manifest says so.
    #[test]
    fn a_relative_stands_in() {
        let (dir, store) = jars("store-relative", &["26.2", "26.3", "1.16.5"]);
        let nowhere: Socks5Proxy = "socks5h://127.0.0.1:1".parse().unwrap();
        let store = store.proxy(Some(nowhere));
        fresh(&store, V26_4, built).unwrap();
        let m = json(&store, V26_4);
        assert_eq!((&m["id"], &m["jar"]), (&"26.4.1".into(), &"26.3".into()));
        let old = AssetVersion::ALL[0];
        assert!(fresh(&store, old, built).is_err(), "no relative");
        let e = store.get_with(old, |_, _| unreachable!()).unwrap_err();
        assert!(!e.to_string().is_empty(), "not tried again at once");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
