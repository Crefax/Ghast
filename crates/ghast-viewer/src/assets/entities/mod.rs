//! How entities look, taken out of the client jar while it is there: the geometry of their models, which
//! texture and model a renderer picks when, what it draws over them, and the keyframe animations. All
//! of it is code in the client, so [`super::jvm`] runs that code. `data` has what comes out.

mod blocks;
pub mod data;
mod kinds;
mod legacy;
mod modern;
mod names;
mod parts;
mod rules;
mod stock;
mod tables;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::io::{Error, Result};
use std::path::Path;
use std::rc::Rc;

use super::jar::{self, Zip};
use super::jvm::run::{STACK, Vm};
use super::store::Built;
use super::versions::{AssetVersion, Family};
use names::Names;
use stock::Stock;

/// Values the machine may keep: the largest version needs a tenth of it.
const ROOM: usize = 8 << 20;
/// Steps for the tables of models and animations.
const STEPS: u64 = 40_000_000;

/// `AdultCowModel` → `adult_cow_model`.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() && !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
        out.push(match c {
            '$' => '_',
            c => c.to_ascii_lowercase(),
        });
    }
    out
}

/// Whether the entity files are made from this file of the jar.
#[must_use]
pub fn wants(name: &str) -> bool {
    stock::wants(name)
}

/// The files of the entities of `v`. Without them the page has its older pictures of entities, so whatever is
/// wrong with a jar costs no more than that.
pub fn build(jar: &Path, v: &AssetVersion) -> Result<Vec<Built>> {
    // (the names in the code of the older jars are known for one jar each)
    if v.family != Family::Modern && jar::sha1_file(jar)? != v.sha1 {
        log::warn!("[viewer] {} assets: no entities, another client jar", v.id);
        return Ok(Vec::new());
    }
    let looks = looks(Zip::open(jar, wants)?, v.id)?;
    if !looks.problems.is_empty() {
        log::warn!(
            "[viewer] {} assets: {} looks of entities are missing",
            v.id,
            looks.problems.len()
        );
        log::debug!("[viewer] {:?}", looks.problems);
    }
    let packs = data::PACKS.into_iter().zip(looks.packs);
    let mut files = vec![Built {
        what: "entities",
        ext: "json",
        body: serde_json::to_vec(&looks.entities)?,
    }];
    files.extend(packs.map(|(what, body)| {
        let ext = "bin";
        Built { what, ext, body }
    }));
    Ok(files)
}

/// The looks of all entities, the packs with their textures, and what was not as expected.
#[derive(Debug)]
pub struct Looks {
    pub entities: data::Entities,
    pub packs: [Vec<u8>; data::PACKS.len()],
    pub problems: Vec<String>,
}

/// Reads the looks out of the jar of a version, opened with [`wants`].
pub fn looks(zip: Zip, version: &str) -> Result<Looks> {
    // (the machine calls itself for every call of the client's code)
    std::thread::scope(|s| {
        let thread = std::thread::Builder::new()
            .name("viewer-entities".into())
            .stack_size(STACK);
        let run = thread.spawn_scoped(s, || extract(zip, version))?;
        run.join()
            .map_err(|_| Error::other("reading the entities failed"))?
    })
}

fn extract(mut zip: Zip, version: &str) -> Result<Looks> {
    let mut stock = Stock::read(&mut zip)?;
    let mut classes: Vec<String> = zip
        .names()
        .filter_map(|n| Some(n.strip_suffix(".class")?.to_string()))
        .collect();
    classes.sort_unstable();
    let zip = Rc::new(RefCell::new(zip));
    let source = |name: &str| {
        let file = zip.borrow_mut().read(&format!("{name}.class"));
        file.ok().flatten()
    };
    if let Some(names) = Names::of(version) {
        let policy = |class: &str| legacy::policy(names.core, class);
        let mut vm = Vm::new(Box::new(source), policy, STEPS, ROOM);
        legacy::Legacy::new(&mut vm, &mut stock, &names).run();
    } else {
        let mut vm = Vm::new(Box::new(source), modern::policy, STEPS, ROOM);
        modern::Modern::new(&mut vm, &mut stock).run(&classes);
        rules::settle(&mut stock);
    }
    let mut zip = zip.borrow_mut();
    tables::variants(&mut zip, &mut stock)?;
    tables::professions(&mut stock);
    tables::equipment(&mut zip, &mut stock)?;
    tables::trims(&mut zip, &mut stock)?;
    tables::paintings(&mut zip, &mut stock)?;
    blocks::blocks(&mut stock);
    // (a block's model and a single part have no class that moves them)
    let data::Entities {
        entities,
        blocks,
        poses,
        ..
    } = &mut stock.out;
    let of_entities = entities.values().flat_map(|e| {
        let extras = e.extras.iter().flat_map(|x| x.models.values());
        e.models.values().chain(extras)
    });
    for model in of_entities.chain(blocks.values().flat_map(|b| b.models.values())) {
        if !poses.contains_key(&model.pose) {
            poses.insert(model.pose.clone(), data::Pose::default());
        }
    }
    Ok(Looks {
        entities: stock.out,
        packs: stock.packs,
        problems: stock.problems,
    })
}
