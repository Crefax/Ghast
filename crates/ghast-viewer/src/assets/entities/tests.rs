//! What needs no client jar, and, ignored, what does: put the jars as `<id>.jar` (`1.8.9.jar`, …, `26.4.1.jar`;
//! the ones that are missing are skipped) in a folder and run
//!
//! ```text
//! GHAST_VIEWER_JARS=<folder> cargo test -p ghast-viewer --lib entities::tests -- --ignored --nocapture
//! ```
//!
//! Vanilla's own tables are not in the repository, only the SHA-1 of a text of them; the programs in
//! `tests/java` write that text from the real classes.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use sha1::Digest as _;

use super::data::*;
use super::names::Names;
use super::parts::{Models, Pen, hooks, scaled};
use super::*;
use crate::assets::jar::tests::{scratch, zip};
use crate::assets::jvm::class::{ClassFile, signature};
use crate::assets::jvm::run::{Ref, Value};

fn on_a_big_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        let thread = std::thread::Builder::new().stack_size(STACK);
        thread.spawn_scoped(s, f).unwrap().join().unwrap()
    })
}

fn jars(of: impl Fn(&AssetVersion) -> bool) -> Vec<(&'static AssetVersion, PathBuf)> {
    let dir = std::env::var_os("GHAST_VIEWER_JARS").expect("GHAST_VIEWER_JARS: a folder of jars");
    let at = |v: &'static AssetVersion| (v, Path::new(&dir).join(format!("{}.jar", v.id)));
    let found: Vec<_> = AssetVersion::ALL
        .into_iter()
        .filter(|v| of(v))
        .map(at)
        .filter(|(_, p)| p.is_file())
        .collect();
    assert!(!found.is_empty(), "no jar in {}", Path::new(&dir).display());
    found
}

fn sha1_of(text: &str) -> String {
    let sum = sha1::Sha1::digest(text.as_bytes());
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bits of floats, both zeros the same.
fn hex(out: &mut String, values: &[f32]) {
    for v in values {
        write!(out, " {:x}", (v + 0.0).to_bits()).unwrap();
    }
}

fn reals(out: &mut String, values: &[Real]) {
    hex(out, &values.iter().map(|v| v.0).collect::<Vec<_>>());
}

// ---- without a jar

#[test]
fn the_page_knows_the_packs_in_the_same_order() {
    let types = include_str!("../../../web/src/shared/entity-data.ts");
    let quoted: Vec<String> = PACKS.iter().map(|p| format!("'{p}'")).collect();
    let line = format!("ENTITY_PACKS = [{}] as const", quoted.join(", "));
    assert!(types.contains(&line), "{line}");
    let manifest = include_str!("../../../web/src/shared/data.ts");
    for name in ["entities"].iter().chain(&PACKS) {
        assert!(
            manifest.contains(&format!("    {name}?: string;")),
            "{name}"
        );
    }
}

#[test]
fn defaults_are_left_out() {
    let mut part = Part::new("head", Some(0));
    part.cubes.push(Cube {
        uv: [Real(0.0), Real(8.0)],
        from: vec3([-4.0, -8.0, -4.5]),
        size: vec3([8.0; 3]),
        grow: Vec3::default(),
        mirror: false,
        uv_scale: [Real(1.0); 2],
        sides: ALL_SIDES,
    });
    let tree = Tree {
        size: [64, 32],
        parts: vec![Part::new("", None), part],
    };
    let text = r#"{"size":[64,32],"parts":[{"name":""},{"name":"head","parent":0,"cubes":[{"uv":[0,8],"from":[-4,-8,-4.5],"size":[8,8,8]}]}]}"#;
    assert_eq!(serde_json::to_string(&tree).unwrap(), text);
    let look = EntityLook {
        renderer: "cow".to_string(),
        rules: vec![Rule {
            when: [("baby".to_string(), Is::True)].into(),
            tex: Some(3),
            model: None,
        }],
        ..EntityLook::default()
    };
    let text = r#"{"renderer":"cow","models":{},"rules":[{"when":{"baby":true},"tex":3}]}"#;
    assert_eq!(serde_json::to_string(&look).unwrap(), text);
}

#[test]
fn a_smaller_model_stands_on_the_ground() {
    let mut leg = Part::new("leg", Some(0));
    leg.at = vec3([2.0, 12.0, 0.0]);
    let tree = Tree {
        size: [64, 32],
        parts: vec![Part::new("", None), leg],
    };
    let small = scaled(&tree, 0.5);
    let [_, whole, leg] = &small.parts[..] else {
        panic!("{small:?}");
    };
    assert_eq!((whole.parent, leg.parent), (Some(0), Some(1)));
    // the ground is 1.501 blocks below a model's origin
    let ground = 1.501 * 16.0;
    let down = |y: f32| whole.at[1].0 + whole.scale[1].0 * y;
    assert!((down(ground) - ground).abs() < 1e-5);
}

/// A list of names with a slip in it would lose something without a word.
#[test]
fn the_lists_of_names_are_whole() {
    for (version, text, expected) in [
        ("1.8.9", include_str!("names-1.8.9.txt"), [46, 58, 14]),
        ("1.12.2", include_str!("names-1.12.2.txt"), [59, 81, 20]),
        ("1.16.5", include_str!("names-1.16.5.txt"), [79, 107, 27]),
    ] {
        let mut seen = BTreeSet::new();
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            let known = [
                "pose", "renderer", "extra", "fields", "entity", "layer", "answer",
            ];
            assert!(
                known.contains(&words[0]) && words.len() > 2,
                "{version}: {line}"
            );
            assert!(seen.insert(line), "{version}: twice {line}");
        }
        let names = Names::of(version).unwrap();
        let counts = [names.poses.len(), names.entities.len(), names.layers.len()];
        assert_eq!(counts, expected, "{version}");
    }
    assert!(Names::of("26.4.1").is_none());
}

/// Whatever is in the place of the client: an error or an empty list, no panic.
#[test]
fn a_jar_with_nothing_of_use_does_no_harm() {
    let dir = scratch("entities");
    let layers = "net/minecraft/client/model/geom/LayerDefinitions.class";
    let sample = include_bytes!("../jvm/testdata/Sample.class");
    let files: [Vec<(&str, &[u8])>; 3] = [
        vec![],
        vec![(layers, b"\xca\xfe\xba\xbe\0"), ("biu.class", b"")],
        vec![
            (layers, sample),
            ("biu.class", sample),
            (
                "assets/minecraft/textures/entity/cow/cow.png",
                b"no picture",
            ),
            (
                "assets/minecraft/equipment/diamond.json",
                b"{\"layers\": 3}",
            ),
            ("data/minecraft/cow_variant/cold.json", b"[]"),
        ],
    ];
    for (i, files) in files.iter().enumerate() {
        let jar = dir.join(format!("{i}.jar"));
        std::fs::write(&jar, zip(files)).unwrap();
        for v in AssetVersion::ALL {
            let looks = looks(Zip::open(&jar, wants).unwrap(), v.id).unwrap();
            assert!(looks.entities.trees.is_empty(), "{} {i}", v.id);
            assert!(!looks.problems.is_empty(), "{} {i}", v.id);
            // (the names of the older classes are those of one jar)
            let files = build(&jar, v).unwrap();
            assert_eq!(files.is_empty(), v.family != Family::Modern, "{}", v.id);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

// ---- with the real ones

/// Counts of the real jars: textures, trees, layers, entities, clips, equipment, paintings.
const COUNTS: [(&str, [usize; 7]); 7] = [
    ("1.8.9", [158, 122, 154, 64, 0, 6, 26]),
    ("1.12.2", [287, 152, 234, 87, 0, 23, 26]),
    ("1.16.5", [447, 199, 330, 109, 0, 26, 26]),
    ("26.1.2", [853, 256, 416, 157, 74, 45, 51]),
    ("26.2", [817, 253, 358, 158, 74, 45, 51]),
    ("26.3", [835, 254, 361, 161, 74, 45, 51]),
    ("26.4.1", [838, 254, 372, 163, 74, 45, 51]),
];

#[test]
#[ignore = "needs client jars"]
fn everything_comes_out_and_fits_together() {
    let mut wrong = Vec::new();
    for (v, jar) in jars(|_| true) {
        let t0 = Instant::now();
        let looks = looks(Zip::open(&jar, wants).unwrap(), v.id).unwrap();
        let (e, id) = (&looks.entities, v.id);
        let json = serde_json::to_vec(e).unwrap().len() >> 10;
        let packs = looks.packs.each_ref().map(|p| p.len() >> 10);
        let ms = t0.elapsed().as_millis();
        println!("{id}: {ms} ms, JSON {json} KB, packs {packs:?} KB");
        assert!(looks.problems.is_empty(), "{id}: {:#?}", looks.problems);
        let counts = [
            e.textures.len(),
            e.trees.len(),
            e.layers.len(),
            e.entities.len(),
            e.clips.len(),
            e.equipment.len(),
            e.paintings.len(),
        ];
        if !COUNTS.contains(&(id, counts)) {
            wrong.push((id, counts));
        }
        for t in &e.textures {
            let png = &looks.packs[t.pack][t.at..t.at + t.len];
            assert!(png.starts_with(b"\x89PNG"), "{id}: {}", t.name);
        }
        for tree in &e.trees {
            assert!(tree.parts[0].parent.is_none());
            for (i, p) in tree.parts.iter().enumerate().skip(1) {
                assert!(p.parent.is_some_and(|p| p < i), "{id}: {}", p.name);
            }
        }
        assert!(e.layers.values().all(|t| *t < e.trees.len()));
        let known = |model: &ModelUse| {
            let line = std::iter::successors(e.poses.get(&model.pose), |p| {
                p.base.as_ref().map(|b| &e.poses[b])
            });
            // (the classes a model extends end somewhere)
            assert!(line.take(20).count() < 20, "{id}: {}", model.pose);
            e.poses.contains_key(&model.pose) && model.tree < e.trees.len()
        };
        let fit = |of: &str, models: &Named<ModelUse>, rules: &[Rule]| {
            assert!(models.values().all(known), "{id}: {of}");
            for r in rules {
                assert!(r.tex.is_none_or(|t| t < e.textures.len()), "{id}: {of}");
                let model = r.model.as_ref();
                assert!(
                    model.is_none_or(|m| models.contains_key(m)),
                    "{id}: {of}: {r:?}"
                );
            }
        };
        for (name, look) in &e.entities {
            fit(name, &look.models, &look.rules);
            let player = name.starts_with("player");
            // whoever is made of boxes has a texture for every state, but players have their own
            let any = look.rules.iter().any(|r| r.when.is_empty());
            assert!(look.models.is_empty() || any || player, "{id}: {name}");
            for x in &look.extras {
                let models = if x.models.is_empty() {
                    &look.models
                } else {
                    &x.models
                };
                fit(&format!("{name}: {}", x.kind), models, &x.rules);
            }
        }
        for (name, look) in &e.blocks {
            fit(name, &look.models, &look.rules);
        }
        // the cloth of a banner hangs from the top of its bar
        for kind in ["standing_banner", "wall_banner"] {
            let part = |layer: &str, name: &str| {
                let tree = &e.trees[e.layers[&format!("{kind}#{layer}")]];
                let part = tree.parts.iter().find(|p| p.name == name);
                part.unwrap_or_else(|| panic!("{id}: {kind}: {name}"))
                    .clone()
            };
            let (cloth, bar) = (part("flag", "flag"), part("main", "bar"));
            let top = bar.at[1].0 + bar.cubes[0].from[1].0;
            assert_eq!(cloth.at[1].0, top, "{id}: {kind}");
        }
        for clip in e.poses.values().flat_map(|p| p.clips.values()) {
            assert!(e.clips.contains_key(clip), "{id}: {clip}");
        }
        let places = e.equipment.values().flat_map(|e| e.values().flatten());
        assert!(places.clone().all(|l| l.tex < e.textures.len()), "{id}");
        assert!(places.count() > 0, "{id}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn part(out: &mut String, tree: &Tree, i: usize, path: &str) {
    let p = &tree.parts[i];
    write!(out, "part {path}").unwrap();
    for v in [p.at, p.rot, p.scale] {
        reals(out, &v);
    }
    out.push('\n');
    for c in &p.cubes {
        out.push_str("cube");
        reals(out, &c.uv);
        for v in [c.from, c.size, c.grow] {
            reals(out, &v);
        }
        reals(out, &c.uv_scale);
        writeln!(out, " {} {}", u8::from(c.mirror), c.sides).unwrap();
    }
    let of_it = |c: &usize| tree.parts[*c].parent == Some(i);
    let mut children: Vec<usize> = (0..tree.parts.len()).filter(of_it).collect();
    children.sort_by_key(|c| &tree.parts[*c].name);
    for c in children {
        part(out, tree, c, &format!("{path}/{}", tree.parts[c].name));
    }
}

/// Every layer and every animation of 26.x, field by field: what `EntityTables.java` prints.
#[test]
#[ignore = "needs client jars"]
fn layers_and_animations_are_those_of_the_real_classes() {
    for (v, jar) in jars(|v| v.family == Family::Modern) {
        let e = looks(Zip::open(&jar, wants).unwrap(), v.id)
            .unwrap()
            .entities;
        let mut out = String::new();
        for (name, tree) in &e.layers {
            let tree = &e.trees[*tree];
            writeln!(out, "layer {name} {} {}", tree.size[0], tree.size[1]).unwrap();
            part(&mut out, tree, 0, "");
        }
        for (name, clip) in &e.clips {
            write!(out, "clip {name}").unwrap();
            reals(&mut out, &[clip.length]);
            writeln!(out, " {}", u8::from(clip.looping)).unwrap();
            for (bone, channels) in &clip.parts {
                for c in channels {
                    writeln!(out, "channel {bone} {}", c.of).unwrap();
                    for f in &c.frames {
                        out.push_str("frame");
                        reals(&mut out, &[f.t]);
                        reals(&mut out, &f.pre.unwrap_or(f.v));
                        reals(&mut out, &f.v);
                        writeln!(out, " {}", u8::from(f.smooth)).unwrap();
                    }
                }
            }
        }
        if let Some(dir) = std::env::var_os("GHAST_VIEWER_DUMP") {
            std::fs::write(Path::new(&dir).join(format!("tables-{}.txt", v.id)), &out).unwrap();
        }
        let expected = match v.id {
            "26.1.2" => "ee0c6512fad845126add618bafdc68e53b00fc5c",
            "26.2" => "bc85b3e6386467d0b724751bf479d53e783cb49e",
            "26.3" => "7025d21a239f46322f6848bac1cd2795933ce1f6",
            _ => "a323f2f7efd3d755294eb9956c1847ef798e003d",
        };
        assert_eq!(sha1_of(&out), expected, "{}", v.id);
        println!(
            "{}: {} layers, {} clips",
            v.id,
            e.layers.len(),
            e.clips.len()
        );
    }
}

/// The corners of a box's sides and where they are in the texture, as `Cube` in entity-data.ts says.
fn corners(c: &Cube) -> BTreeSet<String> {
    let [[x, y, z], [w, h, d], grow] = [c.from, c.size, c.grow].map(|v| v.map(|v| v.0));
    let mut ends = [[x, x + w], [y, y + h], [z, z + d]];
    for (end, grow) in ends.iter_mut().zip(grow) {
        *end = [end[0] - grow, end[1] + grow];
    }
    if c.mirror {
        ends[0].reverse();
    }
    let ([u, v], [tw, th]) = (c.uv.map(|v| v.0), c.uv_scale.map(|v| v.0));
    // per side: its axis and end, the axis u runs along, from which end, and v the same; u and v there
    let sides = [
        ((1, 0), (0, 0), (2, 1), [u + d, u + d + w], [v, v + d]),
        (
            (1, 1),
            (0, 0),
            (2, 1),
            [u + d + w, u + d + w + w],
            [v, v + d],
        ),
        ((0, 0), (2, 1), (1, 0), [u, u + d], [v + d, v + d + h]),
        (
            (2, 0),
            (0, 0),
            (1, 0),
            [u + d, u + d + w],
            [v + d, v + d + h],
        ),
        (
            (0, 1),
            (2, 0),
            (1, 0),
            [u + d + w, u + d + w + d],
            [v + d, v + d + h],
        ),
        (
            (2, 1),
            (0, 1),
            (1, 0),
            [u + d + w + d, u + d + w + d + w],
            [v + d, v + d + h],
        ),
    ];
    let mut all = BTreeSet::new();
    for ((axis, end), (along_u, from_u), (along_v, from_v), us, vs) in sides {
        for (i, u) in us.into_iter().enumerate() {
            for (k, v) in vs.into_iter().enumerate() {
                let mut at = [0.0; 3];
                at[axis] = ends[axis][end];
                at[along_u] = ends[along_u][i ^ from_u];
                at[along_v] = ends[along_v][k ^ from_v];
                let mut line = "side".to_string();
                hex(&mut line, &at);
                hex(&mut line, &[u / tw, v / th]);
                all.insert(line + "\n");
            }
        }
    }
    all
}

/// The parts in a value, in lists and arrays, and all below them.
fn find(models: &Models<'_, '_>, v: Value, found: &mut Vec<Ref>) {
    if models.is_part(v) {
        if let Value::Ref(r) = v
            && !found.contains(&r)
        {
            found.push(r);
            for c in models.children(r) {
                find(models, Value::Ref(c), found);
            }
        }
    } else {
        for v in models.vm.elements(v).unwrap_or_default() {
            find(models, v, found);
        }
    }
}

/// The parts and boxes that every constructor of every model class makes, up to 1.16.5: what
/// `ModelTables.java` prints.
#[test]
#[ignore = "needs client jars"]
fn models_are_those_of_the_real_classes() {
    for (v, jar) in jars(|v| v.family != Family::Modern) {
        let (count, out) = on_a_big_stack(|| constructed(v.id, &jar));
        if let Some(dir) = std::env::var_os("GHAST_VIEWER_DUMP") {
            std::fs::write(Path::new(&dir).join(format!("models-{}.txt", v.id)), &out).unwrap();
        }
        let expected = match v.id {
            "1.8.9" => (124, "9b10360d33ae0070a91231f1f25772753c50aec8"),
            "1.12.2" => (150, "34c19162b8004e2559a4c4fcc81ed81d3866acdf"),
            _ => (178, "e0d3ba4b81333e1c30d55d406791b84176bc6bec"),
        };
        assert_eq!((count, &*sha1_of(&out)), expected, "{}", v.id);
        println!("{}: {count} models", v.id);
    }
}

fn constructed(version: &str, jar: &Path) -> (usize, String) {
    let names = Names::of(version).unwrap();
    let zip = RefCell::new(Zip::open(jar, wants).unwrap());
    let read = |name: &str| zip.borrow_mut().read(&format!("{name}.class")).unwrap();
    let policy = |class: &str| legacy::policy(names.core, class);
    let mut vm = Vm::new(Box::new(read), policy, 100_000_000, 32 << 20);
    let pen = Rc::new(RefCell::new(Pen::new()));
    hooks(&mut vm, &names, &pen);
    let (mut count, mut out) = (0, String::new());
    let classes: BTreeSet<&str> = names.poses.keys().copied().collect();
    for class in classes {
        // (1.12.2's boat wants a graphics card in its constructor)
        let file = ClassFile::parse(&read(class).unwrap()).unwrap();
        if file.flags & 0x400 != 0 || (version, class) == ("1.12.2", "bpj") {
            continue;
        }
        let make = file.methods.iter().filter(|m| *m.name == *"<init>");
        let mut make: Vec<Rc<str>> = make.map(|m| Rc::clone(&m.desc)).collect();
        make.sort_unstable();
        for (desc, round) in make.iter().flat_map(|d| [(d, 0u8), (d, 1)]) {
            let mut ints = 0;
            let args = signature(desc).0.into_iter().map(|p| match p {
                "F" => Value::Float(f32::from(round) * 0.5),
                "Z" => Value::Int(round.into()),
                "I" => {
                    ints += 1;
                    Value::Int(if ints % 2 == 1 || round == 1 { 64 } else { 32 })
                }
                _ => Value::Null,
            });
            let args: Vec<Value> = args.collect();
            let model = vm.construct(class, desc, &args).unwrap();
            let models = Models {
                vm: &mut vm,
                names: &names,
                pen: &pen,
            };
            let mut parts = Vec::new();
            for (_, v) in models.vm.fields(model) {
                find(&models, v, &mut parts);
            }
            let mut texts: Vec<String> = parts.iter().map(|p| part_of(&models, *p)).collect();
            texts.sort_unstable();
            writeln!(out, "model {class} {desc} {round}").unwrap();
            out.extend(texts);
            count += 1;
        }
    }
    (count, out)
}

fn part_of(models: &Models<'_, '_>, part: Ref) -> String {
    let mut out = "part".to_string();
    let pose = models.pose_of(part).map(|v| v.number().unwrap());
    hex(&mut out, &pose[..6]);
    writeln!(out, " {} {}", pose[6], models.children(part).len()).unwrap();
    let boxes = models.vm.field(Value::Ref(part), models.names.core.cubes);
    for b in models.vm.elements(boxes.unwrap()).unwrap() {
        out.push_str("box\n");
        out.extend(corners(&models.cube(b).unwrap()));
    }
    out
}
