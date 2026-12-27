//! Builds the files of a version's data set from a client jar.

use std::io::{Error, Result};
use std::path::Path;

use super::blocks::{self, Resolved};
use super::jar::Zip;
use super::store::Built;
use super::versions::AssetVersion;
use super::{biomes, entities, gui, items, states};

/// Opens a client jar for the builder: only the folders it reads.
pub fn open(jar: &Path) -> Result<Zip> {
    Zip::open(jar, |n| {
        let assets = n.strip_prefix("assets/minecraft/");
        assets.is_some_and(|n| {
            ["blockstates/", "models/", "textures/"]
                .iter()
                .any(|f| n.starts_with(f))
        }) || n.starts_with("data/minecraft/worldgen/biome/")
            || items::wants(n)
            || gui::wants(n)
    })
}

/// Resolves the blocks of `v` with the jar's files.
pub fn resolve(zip: &mut Zip, v: &'static AssetVersion) -> Result<Resolved> {
    let states = states::of(v).ok_or_else(|| {
        let feature = v.id.split('.').take(2).collect::<Vec<_>>().join("_");
        Error::other(format!("built without the feature v{feature}"))
    })?;
    blocks::resolve(zip, v, states)
}

/// Every file of the data set of `v`.
pub fn build(jar: &Path, v: &'static AssetVersion) -> Result<Vec<Built>> {
    let mut zip = open(jar)?;
    let mut r = resolve(&mut zip, v)?;
    if !r.problems.is_empty() {
        // (a changed jar, or a relative's: those blocks show the missing model)
        log::warn!(
            "[viewer] {} assets: {} blocks, models or textures are missing",
            v.id,
            r.problems.len()
        );
        log::debug!("[viewer] {:?}", r.problems);
    }
    // (the world is drawn without what cannot be read)
    let mut more = Vec::new();
    let mut add = |what: &str, built: Result<Vec<Built>>| match built {
        Ok(files) => more.extend(files),
        Err(e) => log::warn!("[viewer] {} assets: no {what}: {e}", v.id),
    };
    // before the block pack: items bring a few textures of their own to it
    let items = items::build(&mut zip, v, &r.blocks, &mut r.textures);
    add("items", items);
    add("screen", gui::build(&mut zip, v));
    let (textures, pack) = r.textures.pack();
    r.blocks.textures = textures;
    let biomes = biomes::biomes(&mut zip, v)?;
    let file = |what, ext, body| Built { what, ext, body };
    let mut files = vec![
        file("blocks", "json", serde_json::to_vec(&r.blocks)?),
        file("states", "bin", r.states.to_bytes()),
        file("blockPack", "bin", pack),
        file("biomes", "json", serde_json::to_vec(&biomes)?),
        file("colormaps", "bin", biomes::colormaps(&mut zip)?),
    ];
    drop((r, zip));
    add("entities", entities::build(jar, v));
    files.extend(more);
    Ok(files)
}
