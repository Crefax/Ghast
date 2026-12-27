//! The page's files: the web bundle (embedded at build time from `web/dist`), served under
//! content-hashed names (`v2/app.<hash>.js`, …) so pages cache them for good. What a session is
//! drawn with comes from its version's own client jar: see [`store`].

pub mod atlas;
pub mod biomes;
pub mod blocks;
pub mod build;
pub mod data;
pub mod entities;
pub mod gui;
pub mod items;
pub mod jar;
pub mod jvm;
pub mod png;
pub mod rules;
pub mod states;
pub mod store;
pub mod textures;
pub mod versions;

use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;

use bytes::Bytes;
use sha1::Digest as _;

use store::AssetStore;

const APP: &[u8] = include_bytes!("../../web/dist/app.js");
const WORKER: &[u8] = include_bytes!("../../web/dist/worker.js");
const PAGE: &str = include_str!("../../web/dist/page.html");

/// Says which script and worker a page runs: `HELLO` has it, and the page itself
/// (`window.__VIEWER.build`). One that stayed open over an update of the bot sees that it is old.
pub fn page_build() -> &'static str {
    static BUILD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BUILD.get_or_init(|| hash10(&[hash10(APP), hash10(WORKER)].concat().into_bytes()))
}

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

/// Removes what earlier releases built for the page out of the 1.8.9 jar: `<built>/page/`, up to
/// 0.9.2 `<built>/<16 hex digits>/`.
fn remove_old_builds(built: &Path) {
    for e in std::fs::read_dir(built).into_iter().flatten().flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let key = name.split('.').next().unwrap_or_default();
        if name == "page" || (key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit())) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

impl Assets {
    /// The page, and the store's folder without what no release needs any more.
    pub(crate) fn load(store: &AssetStore) -> Assets {
        remove_old_builds(&store.built());
        Self::embedded()
    }

    pub(crate) fn embedded() -> Assets {
        let mut files = HashMap::new();
        let mut script = |stem: &str, body: &'static [u8]| -> String {
            let name = format!("{stem}.{}.js", hash10(body));
            let asset = Asset {
                content_type: "application/javascript; charset=utf-8",
                body: Bytes::from_static(body),
                gzip: Some(gzip(body)),
            };
            files.insert(name.clone(), asset);
            format!("v2/{name}")
        };
        let worker = script("worker", WORKER);
        let page = PAGE.replace("%APP%", &script("app", APP)).replace(
            "'%WORKER%'",
            &format!("'{worker}', build: '{}'", page_build()),
        );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_names_its_scripts() {
        let a = Assets::embedded();
        assert!(!a.page().contains("%APP%") && !a.page().contains("%WORKER%"));
        assert_eq!(a.files.len(), 2);
        for name in a.files.keys() {
            assert!(a.page().contains(&format!("v2/{name}")), "{name}");
        }
        let viewer = a.page().split("window.__VIEWER = {").nth(1).unwrap();
        let viewer = viewer.split('}').next().unwrap();
        let build = format!("build: '{}'", page_build());
        assert!(viewer.contains("worker: 'v2/worker.") && viewer.contains(&build));
        assert_eq!(page_build().len(), 10);
    }

    /// The folders of earlier releases go, those of the versions' data sets stay.
    #[test]
    fn builds_of_earlier_releases_are_removed() {
        let built = std::env::temp_dir().join(format!("ghast-assets-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&built);
        let old = [
            "page/0123456789abcdef",
            "0123456789abcdef",
            "0123456789abcdef.7.tmp",
        ];
        let kept = ["1.8.9/0123456789abcdef", "26.4.1/0123456789abcdef"];
        for dir in old.iter().chain(&kept) {
            std::fs::create_dir_all(built.join(dir)).unwrap();
        }
        remove_old_builds(&built);
        assert!(old.iter().all(|d| !built.join(d).exists()));
        assert!(!built.join("page").exists());
        assert!(kept.iter().all(|d| built.join(d).exists()));
        let _ = std::fs::remove_dir_all(&built);
        remove_old_builds(&built); // nothing there: nothing to do
    }
}
