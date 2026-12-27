//! The data sets built from real client jars. CI has none: put them as `<id>.jar` (`1.8.9.jar`, …,
//! `26.4.1.jar`; the ones that are missing are skipped) in a folder and run
//!
//! ```text
//! GHAST_VIEWER_JARS=<folder> cargo test -p ghast-viewer --test assets_from_jars -- --ignored --nocapture
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use ghast_viewer::assets::blocks::Resolved;
use ghast_viewer::assets::build;
use ghast_viewer::assets::data::{Alpha, Blocks, Part, Tint};
use ghast_viewer::assets::store::AssetStore;
use ghast_viewer::assets::versions::{AssetVersion, Family};

fn jars() -> Vec<(&'static AssetVersion, PathBuf)> {
    let dir = std::env::var_os("GHAST_VIEWER_JARS").expect("GHAST_VIEWER_JARS: a folder of jars");
    let at = |v: &'static AssetVersion| (v, Path::new(&dir).join(format!("{}.jar", v.id)));
    let found: Vec<_> = AssetVersion::ALL
        .into_iter()
        .map(at)
        .filter(|(_, p)| p.is_file())
        .collect();
    assert!(!found.is_empty(), "no jar in {}", Path::new(&dir).display());
    found
}

fn resolve(v: &'static AssetVersion, jar: &Path) -> Resolved {
    build::resolve(&mut build::open(jar).unwrap(), v).unwrap()
}

fn refs(b: &Blocks, visual: usize) -> Vec<usize> {
    let of = |p: &Part| match p {
        Part::One(r) => vec![*r],
        Part::Choice(l) => l.iter().map(|c| c.0).collect(),
    };
    b.visuals[visual].iter().flat_map(of).collect()
}

/// The most memory this process ever had, in MB.
fn peak_mb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
    line.and_then(|l| l.trim().split(' ').next()?.parse::<u64>().ok())
        .unwrap_or(0)
        / 1024
}

/// Every state finds exactly one variant, every model and texture is in the jar, and every number
/// points at something.
#[test]
#[ignore = "needs client jars"]
fn nothing_is_missing() {
    for (v, jar) in jars() {
        let r = resolve(v, &jar);
        let (b, id) = (&r.blocks, v.id);
        let p = &r.problems;
        assert!(p.is_empty(), "{id}: {p:#?}");
        let (textures, pack) = r.textures.pack();
        let mut used = BTreeSet::new();
        for (i, s) in r.states.0.iter().enumerate() {
            let visual = usize::from(s.visual);
            assert_ne!(visual, 1, "{id}: state {i} has the missing model");
            for x in refs(b, visual) {
                used.insert(b.refs[x].model);
            }
            assert!(usize::from(s.outline) < b.shapes.len(), "{id}: state {i}");
            assert!(
                usize::from(s.groups) < b.group_sets.len(),
                "{id}: state {i}"
            );
            assert!(
                usize::from(s.own.max(s.cover)) < b.side_sets.len(),
                "{id}: state {i}"
            );
        }
        for set in &b.side_sets {
            assert!(set.iter().all(|s| usize::from(*s) < b.sides.len()), "{id}");
        }
        for m in used {
            for f in b.models[m]
                .elements
                .iter()
                .flat_map(|e| e.faces.0.iter().flatten())
            {
                assert!(f.tex > 0 && f.tex < textures.len(), "{id}: model {m}");
                let inside = |c: f64| (-1e-6..=16.0 + 1e-6).contains(&c);
                assert!(
                    f.uv.iter().all(|c| inside(c.0)),
                    "{id}: model {m}: {:?}",
                    f.uv
                );
            }
        }
        let chain = |size: u32| (0..=size.ilog2()).map(|l| 4 << (2 * l)).sum::<usize>();
        let sizes = textures.iter().map(|t| t.count as usize * chain(t.size));
        assert_eq!(pack.len(), sizes.sum::<usize>(), "{id}");
        assert_eq!(b.destroy.len(), 10);
        assert!(b.destroy.iter().all(|t| *t > 0), "{id}");
        let f = &b.fluids;
        assert!(
            [f.water.still, f.water.flow, f.lava.still, f.lava.flow]
                .iter()
                .all(|t| *t > 0)
        );
    }
}

/// The states a block has models for, or the entity renderer draws: the rest is meant to be empty.
#[test]
#[ignore = "needs client jars"]
fn every_block_is_drawn_by_somebody() {
    for (v, jar) in jars() {
        let r = resolve(v, &jar);
        let b = &r.blocks;
        let (mut empty, mut entity): (BTreeSet<&str>, BTreeMap<&str, usize>) = Default::default();
        for info in &b.blocks {
            let draws = (info.first..info.first + info.count).any(|s| {
                let visual = usize::from(r.states.0[s as usize].visual);
                let drawn = |x: usize| !b.models[b.refs[x].model].elements.is_empty();
                refs(b, visual).into_iter().any(drawn)
            });
            if let Some(kind) = info.entity {
                *entity.entry(kind).or_default() += 1;
            } else if !draws && info.fluid.is_none() {
                empty.insert(&info.name);
            }
        }
        println!("{}: empty {empty:?}\n  entities {entity:?}", v.id);
        let nothing = [
            "air",
            "barrier",
            "bubble_column",
            "cave_air",
            "light",
            "structure_void",
            "void_air",
        ];
        let rest: Vec<_> = empty.iter().filter(|n| !nothing.contains(n)).collect();
        assert!(rest.is_empty(), "{}: {rest:?}", v.id);
    }
}

/// Faces of blocks whose look everybody knows.
#[test]
#[ignore = "needs client jars"]
fn known_blocks_look_right() {
    for (v, jar) in jars() {
        let r = resolve(v, &jar);
        let (b, id) = (&r.blocks, v.id);
        let (textures, _) = r.textures.pack();
        let name = |old: &'static str, new: &'static str| {
            if v.family == Family::Legacy { old } else { new }
        };
        let info = |n: &str| {
            b.blocks
                .iter()
                .find(|i| i.name == n)
                .unwrap_or_else(|| panic!("{id}: {n}"))
        };
        let first_model = |n: &str| {
            let state = info(n).first as usize;
            let list = refs(b, r.states.0[state].visual.into());
            &b.models[b.refs[list[0]].model]
        };
        let layers = |n: &str| -> BTreeSet<Alpha> {
            let elements = &first_model(n).elements;
            elements
                .iter()
                .flat_map(|e| e.faces.0.iter().flatten())
                .map(|f| f.layer)
                .collect()
        };
        assert_eq!(layers("stone"), [Alpha::Solid].into(), "{id}");
        // (from 26.1 on the model asks for blending)
        let glass = match v.family {
            Family::Modern => Alpha::Translucent,
            _ => Alpha::Cutout,
        };
        assert_eq!(layers("glass"), [glass].into(), "{id}");
        assert_eq!(layers("ice"), [Alpha::Translucent].into(), "{id}");
        assert_eq!(
            info(name("grass", "grass_block")).tint,
            [Tint::Rule("grass_block")]
        );
        let water = b.fluids.water.still;
        assert!(textures[water].frames.len() >= 32, "{id}: water moves");
        assert_eq!(textures[water].alpha, Alpha::Translucent, "{id}");
        // a full cube has six faces that its neighbours can hide
        let stone = &first_model("stone").elements[0].faces.0;
        assert!(
            stone
                .iter()
                .all(|f| f.as_ref().is_some_and(|f| f.cull.is_some())),
            "{id}"
        );
        let state = &r.states.0[info("stone").first as usize];
        for side in b.side_sets[usize::from(state.cover)] {
            assert_eq!(b.sides[usize::from(side)], [0xffff; 16], "{id}");
        }
        assert_eq!(b.shapes[usize::from(state.outline)].len(), 6, "{id}");
        let fire = info("fire").first as usize;
        let flames = refs(b, r.states.0[fire].visual.into()).len();
        assert!(flames > 1 || id == "1.8.9", "{id}");
        assert!(
            b.blocks
                .windows(2)
                .all(|w| w[0].first + w[0].count <= w[1].first),
            "{id}"
        );
    }
}

/// What a build costs: printed, with loose limits.
#[test]
#[ignore = "needs client jars"]
fn sizes_and_times() {
    let cache = std::env::temp_dir().join(format!("ghast-assets-times-{}", std::process::id()));
    for (v, jar) in jars() {
        let t0 = Instant::now();
        build::build(&jar, v).unwrap();
        let build = t0.elapsed().as_millis();
        let store = |cache: PathBuf| {
            let t0 = Instant::now();
            let set = AssetStore::new(cache).jar_file(Some(jar.clone())).get(v);
            (set.unwrap(), t0.elapsed().as_millis())
        };
        let (set, first) = store(cache.clone());
        let peak = peak_mb();
        // (another name for the folder: this process has not opened it under that one)
        let (_, again) = store(cache.join("built/.."));
        println!(
            "{}: built in {build} ms, {first} ms with packing; {again} ms at the next start; peak {peak} MB",
            v.id
        );
        let mut all = 0;
        for name in set.names() {
            let f = set.read(name).unwrap().unwrap();
            let size = f.unpacked().unwrap().len();
            println!(
                "  {name:<34} {:>6} KB, gzip {:>4} KB",
                size >> 10,
                f.gzip.len() >> 10
            );
            all += size;
        }
        assert!(all < 32 << 20, "{}", v.id);
    }
    let _ = std::fs::remove_dir_all(&cache);
}
