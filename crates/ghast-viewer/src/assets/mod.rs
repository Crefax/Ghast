//! The page's files: the web bundle (embedded at build time from `web/dist`), the block data and
//! the texture pack (built at run time from the vanilla client jar and cached on disk), all
//! served under content-hashed names (`v2/app.<hash>.js`, …) so pages cache them for good.

pub mod jar;
pub mod models;

use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;

use bytes::Bytes;
use ghast_client::connect::Socks5Proxy;
use sha1::Digest as _;

const APP: &[u8] = include_bytes!("../../web/dist/app.js");
const WORKER: &[u8] = include_bytes!("../../web/dist/worker.js");
const PAGE: &str = include_str!("../../web/dist/page.html");
const IMAGES: &str = include_str!("../../web/dist/images.json");
/// Bumped when the builder's output changes (invalidates cached builds).
const BUILDER: u32 = 2;

/// One served file.
#[derive(Debug, Clone)]
pub struct Asset {
    pub content_type: &'static str,
    pub body: Bytes,
    /// Gzipped body (for clients that accept it).
    pub gzip: Option<Bytes>,
}

/// The page and its files.
#[derive(Debug)]
pub struct Assets {
    files: HashMap<String, Asset>,
    page: String,
}

fn hash10(b: &[u8]) -> String {
    sha1::Sha1::digest(b)[..5]
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn gzip(b: &[u8]) -> Bytes {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = e.write_all(b);
    Bytes::from(e.finish().unwrap_or_default())
}

/// The folder name of a build: another jar, image list, release or [`BUILDER`] is another build.
fn build_key(jar_sum: &str, builder: u32) -> String {
    let mut h = sha1::Sha1::new();
    h.update(jar_sum.as_bytes());
    h.update(IMAGES.as_bytes());
    h.update(env!("CARGO_PKG_VERSION").as_bytes());
    h.update(builder.to_le_bytes());
    h.finalize()[..8]
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// The data and pack built under `key`, from `<built>/<key>/` or by `build` (and kept there).
fn cached(
    built: &Path,
    key: &str,
    build: impl FnOnce() -> std::io::Result<(Vec<u8>, Vec<u8>)>,
) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    let t0 = std::time::Instant::now();
    let dir = built.join(key);
    let sum = |d: &[u8], p: &[u8]| format!("{} {}", hash10(d), hash10(p));
    if let (Ok(d), Ok(p)) = (
        std::fs::read(dir.join("data.json")),
        std::fs::read(dir.join("pack.bin")),
    ) && std::fs::read_to_string(dir.join("sum")).is_ok_and(|s| s == sum(&d, &p))
    {
        return Ok((d, p));
    }
    // (a power cut can leave files that are missing, empty or cut short)
    let _ = std::fs::remove_dir_all(&dir);
    let (d, p) = build()?;
    let tmp = built.join(format!("{key}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    std::fs::write(tmp.join("data.json"), &d)?;
    std::fs::write(tmp.join("pack.bin"), &p)?;
    std::fs::write(tmp.join("sum"), sum(&d, &p))?;
    // another bot process may have built it meanwhile: keep theirs
    if dir.exists() || std::fs::rename(&tmp, &dir).is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    // older builds (not builds under way: `<key>.<pid>.tmp`, which take seconds)
    let under_way = |e: &std::fs::DirEntry| {
        let age = e.metadata().and_then(|m| m.modified()).map(|t| t.elapsed());
        !matches!(age, Ok(Ok(d)) if d.as_secs() > 3600)
    };
    if let Ok(rd) = std::fs::read_dir(built) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n != key && !(n.ends_with(".tmp") && under_way(&e)) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    log::info!(
        "[viewer] built assets in {} ms (data {} KB, pack {} KB)",
        t0.elapsed().as_millis(),
        d.len() >> 10,
        p.len() >> 10
    );
    Ok((d, p))
}

/// The extra images the page needs (from the web bundle).
#[must_use]
pub fn images() -> Vec<String> {
    serde_json::from_str(IMAGES).unwrap_or_default()
}

impl Assets {
    /// Builds (or reads from `cache`) the data and pack from the client jar (`jar`, or the
    /// cached download).
    pub fn load(cache: &Path, jar: Option<&Path>) -> std::io::Result<Assets> {
        Self::load_via(cache, jar, None)
    }

    /// [`Assets::load`], with the download through `proxy`.
    pub(crate) fn load_via(
        cache: &Path,
        jar: Option<&Path>,
        proxy: Option<&Socks5Proxy>,
    ) -> std::io::Result<Assets> {
        let jar_path = jar::client_jar_via(cache, jar, proxy)?;
        let jar_sum = jar::sha1_file(&jar_path)?;
        let key = build_key(&jar_sum, BUILDER);
        let (data, pack) = cached(&cache.join("built"), &key, || build(&jar_path))?;
        Ok(Self::from_parts(data, pack))
    }

    pub(crate) fn from_parts(data: Vec<u8>, pack: Vec<u8>) -> Assets {
        let mut files = HashMap::new();
        let mut name =
            |stem: &str, ext: &str, body: Vec<u8>, ty: &'static str, gz: bool| -> String {
                let n = format!("{stem}.{}.{ext}", hash10(&body));
                let g = gz.then(|| gzip(&body));
                files.insert(
                    n.clone(),
                    Asset {
                        content_type: ty,
                        body: Bytes::from(body),
                        gzip: g,
                    },
                );
                n
            };
        let js = "application/javascript; charset=utf-8";
        let app = name("app", "js", APP.to_vec(), js, true);
        let worker = name("worker", "js", WORKER.to_vec(), js, true);
        let data = name(
            "data",
            "json",
            data,
            "application/json; charset=utf-8",
            true,
        );
        let pack = name("pack", "bin", pack, "application/octet-stream", false);
        let page = PAGE
            .replace("%APP%", &format!("v2/{app}"))
            .replace("%WORKER%", &format!("v2/{worker}"))
            .replace("%DATA%", &format!("v2/{data}"))
            .replace("%PACK%", &format!("v2/{pack}"));
        Assets { files, page }
    }

    /// A file under `v2/`.
    #[must_use]
    pub fn get(&self, file: &str) -> Option<&Asset> {
        self.files.get(file)
    }

    /// The page with the hashed file names.
    #[must_use]
    pub fn page(&self) -> &str {
        &self.page
    }
}

/// Reads the jar and builds `(data.json, pack.bin)`.
pub fn build(jar_path: &Path) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    const PREFIX: &str = "assets/minecraft/";
    let raw = jar::read_zip(jar_path, |n| {
        n.strip_prefix(PREFIX).is_some_and(|r| {
            r.starts_with("blockstates/") || r.starts_with("models/") || r.starts_with("textures/")
        })
    })?;
    let files: models::Files = raw
        .into_iter()
        .filter_map(|(k, v)| Some((k.strip_prefix(PREFIX)?.to_string(), v)))
        .collect();
    if !files.contains_key("textures/blocks/stone.png") {
        return Err(std::io::Error::other("not a client jar (no textures)"));
    }
    let (data, _) = models::build(&files, &images());
    let json = serde_json::to_vec(&data).map_err(std::io::Error::other)?;
    let pack = models::build_pack(&data, &files);
    Ok((json, pack))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The six kinds of infested stone have no blockstates file of their own name in the jar.
    #[test]
    fn infested_stone_has_models() {
        let kinds = [
            "stone",
            "cobblestone",
            "stonebrick_normal",
            "stonebrick_mossy",
            "stonebrick_cracked",
            "stonebrick_chiseled",
        ];
        let model = br##"{"elements": [{"from": [0, 0, 0], "to": [16, 16, 16],
            "faces": {"up": {"texture": "#all"}}}], "textures": {"all": "blocks/stone"}}"##;
        let files: models::Files = kinds
            .iter()
            .map(|k| (format!("models/block/{k}.json"), model.to_vec()))
            .chain([("textures/blocks/stone.png".to_string(), Vec::new())])
            .collect();
        let (data, _) = models::build(&files, &[]);
        let block = data.blocks[97].as_ref().unwrap();
        assert_eq!(block.name, "monster_egg");
        let keys: Vec<&str> = block.variants.keys().map(String::as_str).collect();
        let want: Vec<String> = (0..6).map(|i| format!("v={i},normal")).collect();
        assert_eq!(keys, want);
    }

    /// A build cut short by a crash or a power cut is made again, not served for good.
    #[test]
    fn a_damaged_build_is_not_used() {
        let built = std::env::temp_dir().join(format!("ghast-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&built);
        let parts = || Ok((b"{}".to_vec(), b"pack".to_vec()));
        let builds = std::cell::Cell::new(0);
        let load = || {
            cached(&built, "k", || {
                builds.set(builds.get() + 1);
                parts()
            })
            .unwrap()
        };
        assert_eq!((load(), load()), (parts().unwrap(), parts().unwrap()));
        assert_eq!(builds.get(), 1, "cached");
        for (file, body) in [("pack.bin", &b""[..]), ("data.json", b"{"), ("sum", b"")] {
            std::fs::write(built.join("k").join(file), body).unwrap();
            let before = builds.get();
            assert_eq!(load(), parts().unwrap(), "{file}");
            assert_eq!(load(), parts().unwrap());
            assert_eq!(builds.get(), before + 1, "{file}: built again, once");
        }
        std::fs::remove_file(built.join("k").join("pack.bin")).unwrap();
        let before = builds.get();
        assert_eq!((load(), load()), (parts().unwrap(), parts().unwrap()));
        assert_eq!(builds.get(), before + 1, "a missing file");
        let _ = std::fs::remove_dir_all(&built);
    }

    /// What an older builder made of the same jar is built again, and its folder removed.
    #[test]
    fn a_build_of_an_older_builder_is_not_used() {
        let built = std::env::temp_dir().join(format!("ghast-assets-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&built);
        let load = |builder: u32, data: &[u8]| {
            let parts = (data.to_vec(), Vec::new());
            cached(&built, &build_key("jar", builder), || Ok(parts))
                .unwrap()
                .0
        };
        assert_eq!(load(BUILDER - 1, b"old"), b"old");
        assert_eq!(load(BUILDER - 1, b"-"), b"old", "cached");
        assert_eq!(load(BUILDER, b"new"), b"new");
        assert!(!built.join(build_key("jar", BUILDER - 1)).exists());
        let _ = std::fs::remove_dir_all(&built);
    }

    /// What a killed process left behind goes; a build under way in another one stays.
    #[cfg(unix)] // (the test sets a folder's time through a `File`)
    #[test]
    fn old_unfinished_builds_are_removed() {
        use std::time::{Duration, SystemTime};
        let built = std::env::temp_dir().join(format!("ghast-assets-tmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&built);
        for (dir, ago) in [("k.1.tmp", 7200), ("k.2.tmp", 10)] {
            std::fs::create_dir_all(built.join(dir)).unwrap();
            let time = SystemTime::now() - Duration::from_secs(ago);
            let f = std::fs::File::open(built.join(dir)).unwrap();
            f.set_modified(time).unwrap();
        }
        cached(&built, "k", || Ok((Vec::new(), Vec::new()))).unwrap();
        assert!(!built.join("k.1.tmp").exists());
        assert!(built.join("k.2.tmp").exists());
        let _ = std::fs::remove_dir_all(&built);
    }
}
