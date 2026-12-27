//! Client jars: a zip reader that takes single files out of a jar, what a jar is, and the download
//! from Mojang's servers.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Error, Read, Result, Seek as _, SeekFrom};
use std::path::Path;

use ghast_client::connect::Socks5Proxy;
use sha1::Digest as _;

use super::versions::{AssetVersion, Family};

/// Larger than any file the viewer reads out of a jar.
const MAX_FILE: u64 = 64 << 20;

fn other(e: impl std::fmt::Display) -> Error {
    Error::other(e.to_string())
}

pub(super) fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-1 of a file, hex.
pub fn sha1_file(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut h = sha1::Sha1::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hex(&h.finalize()));
        }
        h.update(&buf[..n]);
    }
}

fn u16_at(b: &[u8], at: usize) -> Result<u16> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| other("zip: truncated"))
}
fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| other("zip: truncated"))
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    /// Where the entry's local header is.
    at: u32,
    packed: u32,
    size: u32,
    method: u16,
}

/// An open zip file (no zip64, no encryption): the directory is in memory, the files stay on disk.
#[derive(Debug)]
pub struct Zip {
    file: File,
    entries: HashMap<String, Entry>,
}

impl Zip {
    /// Opens a zip; `want` picks the names to know about.
    pub fn open(path: &Path, want: impl Fn(&str) -> bool) -> Result<Zip> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        // the end record: its last signature within the final 64 KiB (the comment) + 22 bytes
        let from = len.saturating_sub(65_557);
        file.seek(SeekFrom::Start(from))?;
        let mut tail = Vec::new();
        (&mut file).take(65_557).read_to_end(&mut tail)?;
        let end = tail
            .windows(22)
            .rposition(|w| w[..4] == *b"PK\x05\x06")
            .ok_or_else(|| other("zip: no end of central directory"))?;
        let count = u16_at(&tail, end + 10)?;
        let size = u32_at(&tail, end + 12)?;
        if count == u16::MAX || u64::from(size) > len {
            return Err(other("zip: bad directory size"));
        }
        file.seek(SeekFrom::Start(u32_at(&tail, end + 16)?.into()))?;
        let mut dir = Vec::new();
        (&mut file).take(size.into()).read_to_end(&mut dir)?;
        let (mut at, mut entries) = (0, HashMap::new());
        for _ in 0..count {
            if dir.get(at..at + 4) != Some(b"PK\x01\x02") {
                return Err(other("zip: bad central directory"));
            }
            let name_len = usize::from(u16_at(&dir, at + 28)?);
            let more = u16_at(&dir, at + 30)? as usize + u16_at(&dir, at + 32)? as usize;
            let name = dir
                .get(at + 46..at + 46 + name_len)
                .ok_or_else(|| other("zip: truncated"))?;
            if let Ok(name) = std::str::from_utf8(name)
                && !name.ends_with('/')
                && want(name)
            {
                let entry = Entry {
                    at: u32_at(&dir, at + 42)?,
                    packed: u32_at(&dir, at + 20)?,
                    size: u32_at(&dir, at + 24)?,
                    method: u16_at(&dir, at + 10)?,
                };
                entries.insert(name.to_string(), entry);
            }
            at += 46 + name_len + more;
        }
        Ok(Zip { file, entries })
    }

    /// The names of its files, in no order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// Reads one file (`None`: there is none of that name).
    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        let Some(&e) = self.entries.get(name) else {
            return Ok(None);
        };
        // the local header repeats the name, and its extra field may have another length
        self.file.seek(SeekFrom::Start(e.at.into()))?;
        let mut head = [0; 30];
        self.file.read_exact(&mut head)?;
        let skip = i64::from(u16_at(&head, 26)?) + i64::from(u16_at(&head, 28)?);
        self.file.seek(SeekFrom::Current(skip))?;
        let packed = (&mut self.file).take(e.packed.into());
        let limit = u64::from(e.size).min(MAX_FILE);
        let mut out = Vec::with_capacity(limit as usize);
        match e.method {
            0 => packed.take(limit).read_to_end(&mut out)?,
            8 => flate2::read::DeflateDecoder::new(packed)
                .take(limit)
                .read_to_end(&mut out)?,
            m => return Err(other(format!("zip: method {m} in {name}"))),
        };
        if out.len() as u64 != u64::from(e.size) {
            return Err(other(format!("zip: {name} is cut short")));
        }
        Ok(Some(out))
    }
}

/// The asset version a client jar will do for: by its checksum, else by what it says or holds
/// (another patch, or a changed jar).
pub(super) fn identify(path: &Path, sha1: &str) -> Result<&'static AssetVersion> {
    if let Some(v) = AssetVersion::ALL.into_iter().find(|v| v.sha1 == sha1) {
        return Ok(v);
    }
    const OLD: &str = "assets/minecraft/textures/blocks/stone.png";
    const V1_12: &str = "assets/minecraft/textures/blocks/concrete_black.png";
    let mut zip = Zip::open(path, |n| [OLD, V1_12, "version.json"].contains(&n))?;
    if let Some(json) = zip.read("version.json")? {
        let json: serde_json::Value = serde_json::from_slice(&json)?;
        let id = json["id"].as_str().unwrap_or_default();
        return AssetVersion::ALL
            .into_iter()
            .find(|v| v.patches.contains(&id))
            .ok_or_else(|| other(format!("a client jar of {id}, which the viewer cannot use")));
    }
    let id = if zip.contains(V1_12) {
        "1.12.2"
    } else if zip.contains(OLD) {
        "1.8.9"
    } else {
        return Err(other("not a client jar (no textures)"));
    };
    let v = AssetVersion::by_id(id).filter(|v| v.family == Family::Legacy);
    v.ok_or_else(|| other("not a client jar"))
}

/// Downloads the client jar of `v` to `path`, whose folder exists.
#[cfg(feature = "download")]
pub(super) fn download(v: &AssetVersion, path: &Path, proxy: Option<&Socks5Proxy>) -> Result<()> {
    use std::io::Write as _;
    use std::time::Duration;

    const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
    const MAX_JAR: u64 = 128 << 20;
    // others wait for this download (the store's lock): it must come to an end
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(20 * 60)));
    let agent = crate::download::agent(config, proxy).map_err(other)?;
    let get_json = |url: &str| -> Result<serde_json::Value> {
        let res = agent.get(url).call().map_err(other)?;
        let body = res.into_body().read_to_vec().map_err(other)?;
        serde_json::from_slice(&body).map_err(other)
    };
    log::info!(
        "[viewer] downloading the {} client jar from Mojang (textures and models)",
        v.id
    );
    let manifest = get_json(MANIFEST)?;
    let url = manifest["versions"]
        .as_array()
        .and_then(|l| l.iter().find(|x| x["id"] == v.id))
        .and_then(|v| v["url"].as_str())
        .ok_or_else(|| other("version not in the manifest"))?;
    let version = get_json(url)?;
    let client = &version["downloads"]["client"];
    let jar_url = client["url"]
        .as_str()
        .ok_or_else(|| other("no client download"))?;
    if client["sha1"].as_str() != Some(v.sha1) {
        return Err(other("the manifest's client jar has an unexpected SHA-1"));
    }
    let res = agent.get(jar_url).call().map_err(other)?;
    let mut body = res.into_body().into_with_config().limit(MAX_JAR).reader();
    let part = path.with_extension(format!("jar.{}.part", std::process::id()));
    let fetched = (|| {
        let (mut file, mut hash) = (File::create(&part)?, sha1::Sha1::new());
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = body.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            file.write_all(&buf[..n])?;
        }
        file.sync_all()?;
        let sum = hex(&hash.finalize());
        if sum != v.sha1 {
            return Err(other(format!("downloaded jar has SHA-1 {sum}")));
        }
        std::fs::rename(&part, path)
    })();
    if fetched.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    fetched
}

#[cfg(not(feature = "download"))]
pub(super) fn download(v: &AssetVersion, path: &Path, _proxy: Option<&Socks5Proxy>) -> Result<()> {
    Err(other(format!(
        "no {} client jar at {} (built without the download feature: set ViewerConfig::client_jar \
         or client_jar_dir)",
        v.id,
        path.display()
    )))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write as _;

    use super::*;

    /// A zip with these files, every other one deflated; its local headers have an extra field the
    /// directory does not.
    pub(crate) fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut dir) = (Vec::new(), Vec::new());
        for (i, (name, body)) in files.iter().enumerate() {
            let method = if i % 2 == 0 { 8u16 } else { 0 };
            let packed = if method == 8 {
                let mut e =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                e.write_all(body).unwrap();
                e.finish().unwrap()
            } else {
                body.to_vec()
            };
            let at = out.len() as u32;
            let sizes = [0, packed.len() as u32, body.len() as u32].map(u32::to_le_bytes);
            let head = |v: &mut Vec<u8>, extra: u16| {
                v.extend([20, 0, 0, 0]);
                v.extend(method.to_le_bytes());
                v.extend([0; 4]);
                v.extend(sizes.concat());
                v.extend((name.len() as u16).to_le_bytes());
                v.extend(extra.to_le_bytes());
            };
            out.extend(b"PK\x03\x04");
            head(&mut out, 5);
            out.extend(name.as_bytes());
            out.extend([9; 5]);
            out.extend(&packed);
            dir.extend(b"PK\x01\x02\x14\x00");
            head(&mut dir, 0);
            dir.extend([0; 10]);
            dir.extend(at.to_le_bytes());
            dir.extend(name.as_bytes());
        }
        let (start, count) = (out.len() as u32, files.len() as u16);
        out.extend(&dir);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend([count.to_le_bytes(), count.to_le_bytes()].concat());
        out.extend((dir.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend([3, 0]);
        out.extend(b"end");
        out
    }

    /// A new empty folder with every call, also for the same name: tests run side by side.
    pub(crate) fn scratch(name: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ghast-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn single_files_come_out_of_a_zip() {
        let dir = scratch("zip");
        let path = dir.join("a.jar");
        let long = vec![7u8; 100_000];
        let files: [(&str, &[u8]); 4] = [
            ("a/one.json", b"{}"),
            ("a/two.png", b"stored"),
            ("b/three", &long),
            ("a/", b""),
        ];
        std::fs::write(&path, zip(&files)).unwrap();
        let mut z = Zip::open(&path, |n| n != "a/two.png").unwrap();
        let mut names: Vec<&str> = z.names().collect();
        names.sort_unstable();
        assert_eq!(names, ["a/one.json", "b/three"], "no folders");
        assert_eq!(z.read("b/three").unwrap().as_deref(), Some(&long[..]));
        assert_eq!(z.read("a/one.json").unwrap().as_deref(), Some(&b"{}"[..]));
        assert_eq!(z.read("a/two.png").unwrap(), None);
        let mut z = Zip::open(&path, |n| n.starts_with("a/")).unwrap();
        assert_eq!(
            z.read("a/two.png").unwrap().as_deref(),
            Some(&b"stored"[..])
        );
        // cut short: no panic, no half a file
        let whole = std::fs::read(&path).unwrap();
        for len in (0..whole.len()).step_by(37) {
            std::fs::write(&path, &whole[..len]).unwrap();
            assert!(Zip::open(&path, |_| true).is_err(), "{len} bytes");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_jar_says_what_it_is() {
        let dir = scratch("identify");
        let id = |files: &[(&str, &[u8])]| {
            let path = dir.join("x.jar");
            std::fs::write(&path, zip(files)).unwrap();
            identify(&path, "").map(|v| v.id).ok()
        };
        let stone = ("assets/minecraft/textures/blocks/stone.png", &b""[..]);
        let concrete = "assets/minecraft/textures/blocks/concrete_black.png";
        assert_eq!(id(&[stone]), Some("1.8.9"));
        assert_eq!(id(&[(concrete, b""), stone]), Some("1.12.2"));
        assert_eq!(id(&[("version.json", br#"{"id":"26.4"}"#)]), Some("26.4.1"));
        assert_eq!(
            id(&[("version.json", br#"{"id":"1.16.3"}"#)]),
            Some("1.16.5")
        );
        assert_eq!(id(&[("version.json", br#"{"id":"1.20.4"}"#)]), None);
        assert_eq!(id(&[("other", b"")]), None);
        let _ = std::fs::remove_dir_all(&dir);
        let known = AssetVersion::ALL[5];
        assert_eq!(identify(Path::new("nowhere"), known.sha1).unwrap(), known);
    }
}
