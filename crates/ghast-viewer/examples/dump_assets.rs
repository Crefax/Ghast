//! Builds the page's files for a version from its client jar and writes them to a folder (to inspect
//! what the server serves).
//!
//! ```text
//! cargo run --example dump_assets -- <version, as 1.8.9 or 26.4.1> <out dir> [client.jar]
//! ```
//!
//! Without a jar it is taken from `.cache/ghast-viewer`, downloaded from Mojang if it is not there.

use std::path::{Path, PathBuf};

use ghast_viewer::assets::store::AssetStore;
use ghast_viewer::assets::versions::AssetVersion;

fn write(out: &Path, name: &str, body: &[u8]) -> std::io::Result<()> {
    println!("{name}: {} KB", body.len() >> 10);
    std::fs::write(out.join(name), body)
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let id = args.next().unwrap_or_else(|| "1.8.9".into());
    let version = AssetVersion::by_id(&id).ok_or_else(|| {
        let known: Vec<&str> = AssetVersion::ALL.iter().map(|v| v.id).collect();
        std::io::Error::other(format!("{id}: not one of {}", known.join(", ")))
    })?;
    let out = PathBuf::from(args.next().unwrap_or_else(|| "assets-out".into()));
    let store = AssetStore::new(".cache/ghast-viewer").jar_file(args.next().map(PathBuf::from));
    let jar = store.jar(version)?.path;
    std::fs::create_dir_all(&out)?;
    let t0 = std::time::Instant::now();
    let files = ghast_viewer::assets::build::build(&jar, version)?;
    println!("{id}: built in {} ms", t0.elapsed().as_millis());
    for f in files {
        write(&out, &format!("{}.{}", f.what, f.ext), &f.body)?;
    }
    Ok(())
}
