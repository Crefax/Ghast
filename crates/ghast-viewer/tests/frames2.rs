//! Wire revision 2: known frames. `fixtures/frames2.json` holds the bytes these encoders write; the
//! page's decoder reads the same file in its tests (`web/test/protocol2.test.ts`), which checks
//! the values written here. After a change of the format write it again with
//! `GHAST_WRITE_FIXTURES=1 cargo test -p ghast-viewer --test frames2`.

use ghast_viewer::protocol::{Reader, Writer, kind, messages};
use ghast_viewer::protocol2::{self as p2, Biomes, Cells, ColumnBody, PackedCells, Pos, s};
use serde_json::json;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/frames2.json");

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Value `i` of a list with `kinds` different ones, the same in the web test.
fn value(i: usize, kinds: usize) -> u16 {
    ((i * 7 + i / 16) % kinds * 3 + 1) as u16
}

fn values(n: usize, kinds: usize) -> Vec<u16> {
    (0..n).map(|i| value(i, kinds)).collect()
}

/// Every width: kinds of the sections of the test column (0: 16 bits kept as the values).
const KINDS: [usize; 7] = [1, 2, 4, 11, 200, 300, 1];

fn column(biomes: Biomes<'_>) -> Vec<u8> {
    let packed: Vec<PackedCells> = (KINDS.iter())
        .map(|&k| PackedCells::new(&values(4096, k)))
        .collect();
    let mut sections: Vec<Cells<'_>> = packed.iter().map(PackedCells::as_cells).collect();
    // a width wider than its palette needs, with indices past it (as storage may have them)
    let words = [0xf3_2100_u64; 256];
    sections[6] = Cells::Packed {
        bits: 4,
        palette: &[9, 8, 7],
        words: &words,
    };
    p2::encode_column(&ColumnBody {
        min_section: -4,
        sections,
        biomes,
        tiles: vec![
            ([-32, -64, 63], br#"{"kind":"bed","color":"red"}"#.to_vec()),
            (
                [-17, 319, 48],
                r#"{"kind":"sign","front":{"lines":["","§lÜ",{"text":"x"},""]}}"#.into(),
            ),
        ],
    })
}

fn biome_lists(n: usize, kinds: usize) -> Vec<PackedCells> {
    (0..KINDS.len())
        .map(|i| PackedCells::new(&values(n, (kinds + i) % 7 + 1)))
        .collect()
}

fn frames() -> Vec<(&'static str, Vec<u8>)> {
    let one = |f: &dyn Fn(&mut Writer)| {
        let mut w = Writer::default();
        f(&mut w);
        w.into_vec()
    };
    let (cells, blocks) = (biome_lists(64, 3), biome_lists(4096, 2));
    let refs = |l: &'_ [PackedCells]| -> Vec<Cells<'static>> {
        // (leaked: a test)
        let l: &'static [PackedCells] = Box::leak(l.to_vec().into_boxed_slice());
        l.iter().map(PackedCells::as_cells).collect()
    };
    let flat = PackedCells::new(&values(256, 5));
    vec![
        ("columnFlat", column(Biomes::Flat(flat.as_cells()))),
        ("columnCells", column(Biomes::Cells(refs(&cells)))),
        ("columnBlocks", column(Biomes::Blocks(refs(&blocks)))),
        ("columnNoBiomes", column(Biomes::None)),
        (
            "biomes",
            p2::encode_biomes(&Biomes::Cells(refs(&cells)), KINDS.len()),
        ),
        (
            "changes",
            one(&|w| {
                p2::write_block_events(w, &[([-1, -60, 7], 0, 5), ([8, 319, 9], 1, 255)]);
                p2::write_blocks(
                    w,
                    &[
                        ([-1, -64, 17], 5),
                        ([100_000, 319, -100_000], 0xffff),
                        ([-16, -49, 16], 6),
                        // the last change at a position counts
                        ([-1, -64, 17], 7),
                    ],
                );
                p2::write_tiles(
                    w,
                    &[
                        ([-1, -64, 17], None),
                        (
                            [2, 100, 3],
                            Some(br#"{"kind":"beacon","levels":2}"#.to_vec()),
                        ),
                    ],
                );
                p2::write_cracks(w, &[([-5, -1, 5], 0), ([6, 200, -7], 9)]);
                p2::write_cracks(w, &[]);
                p2::write_lids(w, &[([1, -2, 3], 2)]);
                p2::write_columns_done(w, 225);
            }),
        ),
        (
            "entities",
            one(&|w| {
                spawn().write(w);
                p2::write_entity_json(w, s::META, 7, &json!({"baby": true, "health": 9.5}));
                p2::write_entity_json(w, s::META, 7, &json!({"baby": null, "pose": "swimming"}));
                p2::write_entity_json(w, s::EQUIP2, 7, &json!({"off": {"id": "minecraft:shield"}}));
                status().write(w);
            }),
        ),
        (
            "panels",
            one(&|w| {
                let mut bag = p2::Panel::new(s::INVENTORY2);
                for state in inventories() {
                    bag.set(w, state);
                }
                let mut window = p2::Panel::new(s::WINDOW);
                window.set(
                    w,
                    json!({"id": 3, "kind": "minecraft:furnace", "size": 3, "props": {"0": 5}}),
                );
                window.set(w, serde_json::Value::Null);
                w.json(
                    s::TITLE,
                    &json!({"title": "§lHi", "at": 5, "fadeIn": 10, "stay": 70, "fadeOut": 20}),
                );
                w.json(
                    s::CHAT,
                    &json!({"clear": true, "lines": [{"text": {"text": "a"}, "at": 4}]}),
                );
            }),
        ),
        (
            "effects",
            one(&|w| {
                p2::write_world_events(w, &world_events());
                blast().write(w);
                p2::write_particles(w, &particles());
            }),
        ),
    ]
}

fn world_events() -> [(Pos, i32, i32); 2] {
    [([-1, -64, 7], 2001, 17), ([5, 319, -9], 1505, -1)]
}

fn blast() -> p2::Blast {
    p2::Blast {
        at: [1.5, -60.25, 8.0],
        radius: 3.0,
        blocks: 300,
        particle: "explosion_emitter".into(),
        offsets: vec![[-1, 0, 1], [127, -128, 5]],
    }
}

fn particles() -> [p2::Particles; 2] {
    [
        p2::Particles {
            name: "flame".into(),
            at: [0.5, 70.0, -0.5],
            spread: [0.25, 0.5, 0.25],
            speed: [0.125; 3],
            count: 9,
            even: 0,
            data: json!({}),
        },
        p2::Particles {
            name: "dust".into(),
            at: [-1e6, 70.0, 3.5],
            spread: [1.0, 0.0, 0.0],
            speed: [1.0, 2.0, 3.0],
            count: 0,
            even: 2,
            data: json!({"color": 0xff_8000, "scale": 2}),
        },
    ]
}

/// The json of a particle has 64 KB: one that needs more is left out, not cut in the middle.
#[test]
fn a_particle_with_too_much_to_say() {
    let mut list = particles();
    list[0].data = json!({"item": {"id": "minecraft:stone", "name": "x".repeat(70_000)}});
    let mut w = Writer::default();
    p2::write_particles(&mut w, &list);
    let m = messages(w.as_slice()).next().unwrap().unwrap();
    let read = p2::read_particles(&mut Reader::new(m.body)).unwrap();
    assert_eq!((&read[0].data, &read[1]), (&json!({}), &list[1]));
}

fn spawn() -> p2::Spawn {
    p2::Spawn {
        id: 7,
        kind: kind::MOB,
        ty: "minecraft:drowned".into(),
        uuid: 0x0123_4567_89ab_cdef_0011_2233_4455_6677,
        pos: [1.5, -60.25, -1e6],
        rot: [0.5, -0.25, 3.0],
        size: [0.5, 1.75],
        data: -2,
    }
}

fn status() -> p2::Status {
    p2::Status {
        health: 19.5,
        max_health: 40.0,
        absorption: 4.0,
        food: 17,
        saturation: 0.5,
        xp_level: 70_000,
        xp_progress: 0.75,
        armour: 20,
        air: -7,
        max_air: 300,
        frozen: 141,
        game_mode: 2,
        hardcore: true,
        vehicle: [15.0, 30.0],
        jump: -1.0,
    }
}

/// What the bot's inventory was, one after the other.
fn inventories() -> [serde_json::Value; 3] {
    let sword = json!({"id": "minecraft:diamond_sword", "damage": 3, "name": {"text": "x"}});
    [
        json!({"held": 0, "slots": {"36": sword, "45": {"id": "minecraft:shield"}}}),
        json!({"held": 4, "slots": {"36": sword}, "cursor": {"id": "minecraft:dirt", "count": 9}}),
        // the sword loses its name
        json!({"held": 4, "slots": {"36": {"id": "minecraft:diamond_sword", "damage": 3}}}),
    ]
}

/// The kept frames, byte for byte. Built together with a crate that has serde_json keep the order of
/// fields (`cargo test --workspace`), JSON has its fields in another order, which no page minds: then
/// it is the same bytes in any order.
#[test]
fn known_frames() {
    let two = json!({"b": 0, "a": 0}).to_string();
    let sorted = two.starts_with(r#"{"a""#);
    let frames = frames();
    if std::env::var_os("GHAST_WRITE_FIXTURES").is_some() {
        assert!(sorted, "write them with `-p ghast-viewer`");
        let all = frames
            .iter()
            .map(|(name, b)| ((*name).into(), hex(b).into()));
        let all = serde_json::Value::Object(all.collect());
        std::fs::write(FIXTURE, serde_json::to_string_pretty(&all).unwrap() + "\n").unwrap();
    }
    let kept = std::fs::read_to_string(FIXTURE).unwrap();
    let kept: std::collections::BTreeMap<String, String> = serde_json::from_str(&kept).unwrap();
    assert_eq!(kept.len(), frames.len());
    for (name, bytes) in &frames {
        let same = if sorted {
            kept[*name] == hex(bytes)
        } else {
            let in_order = |hex: &str| {
                let mut b: Vec<_> = hex.as_bytes().chunks(2).map(<[u8]>::to_vec).collect();
                b.sort_unstable();
                b
            };
            in_order(&kept[*name]) == in_order(&hex(bytes))
        };
        assert!(
            same,
            "{name}: the format changed, a page reads another one than the bot writes"
        );
    }
}

#[test]
fn columns_come_back() {
    for (name, body) in &frames()[..4] {
        let c = p2::decode_column(body).unwrap();
        assert_eq!((c.min_section, c.sections.len()), (-4, 7), "{name}");
        for (i, &k) in KINDS.iter().enumerate().take(6) {
            assert_eq!(c.sections[i], values(4096, k), "{name} section {i}");
        }
        // nibbles 0, 0, 1, 2, 3, f, 0 …: past the palette means the first entry
        assert_eq!(c.sections[6][..8], [9, 9, 8, 7, 9, 9, 9, 9]);
        assert_eq!(c.tiles[0].0, [0, -64, 15]);
        assert_eq!(c.tiles[1].0, [15, 319, 0]);
        let (n, len) = match *name {
            "columnFlat" => (1, 256),
            "columnCells" => (7, 64),
            "columnBlocks" => (7, 4096),
            _ => (0, 0),
        };
        assert_eq!(c.biomes.len(), n);
        assert!(c.biomes.iter().all(|b| b.len() == len));
        // cut anywhere: an error, never a panic
        for cut in (0..body.len()).step_by(body.len() / 300 + 1) {
            assert!(p2::decode_column(&body[..cut]).is_err(), "{name} {cut}");
        }
    }
}

#[test]
fn changes_come_back() {
    let bytes = &frames()[5].1;
    let all: Vec<_> = messages(bytes).map(Result::unwrap).collect();
    let types: Vec<u8> = all.iter().map(|m| m.ty).collect();
    assert_eq!(
        types,
        [
            s::BLOCKEVENT,
            s::BLOCKS2,
            s::TILES,
            s::CRACKS2,
            s::CRACKS2,
            s::LIDS,
            s::COLUMNS_DONE
        ]
    );
    let r = |i: usize| Reader::new(all[i].body);
    assert_eq!(
        p2::read_block_events(&mut r(0)).unwrap(),
        [([-1, -60, 7], 0, 5), ([8, 319, 9], 1, 255)]
    );
    let changes: Vec<(Pos, u16)> = p2::read_blocks(&mut r(1)).unwrap();
    assert_eq!(
        changes,
        [
            ([-1, -64, 17], 7),
            ([-16, -49, 16], 6),
            ([100_000, 319, -100_000], 0xffff)
        ]
    );
    let tiles = p2::read_tiles(&mut r(2)).unwrap();
    assert_eq!(tiles[0], ([-1, -64, 17], None));
    assert_eq!(tiles[1].0, [2, 100, 3]);
    assert_eq!(p2::read_marks(&mut r(3)).unwrap().len(), 2);
    assert_eq!(p2::read_marks(&mut r(4)).unwrap(), []);
    assert_eq!(p2::read_marks(&mut r(5)).unwrap(), [([1, -2, 3], 2)]);
}

#[test]
fn entities_and_panels_come_back() {
    let all = frames();
    let of = |name: &str| {
        let bytes = &all.iter().find(|f| f.0 == name).unwrap().1;
        messages(bytes)
            .map(|m| m.map(|m| (m.ty, m.body.to_vec())).unwrap())
            .collect::<Vec<_>>()
    };
    let live = of("entities");
    let types: Vec<u8> = live.iter().map(|m| m.0).collect();
    assert_eq!(types, [s::SPAWN2, s::META, s::META, s::EQUIP2, s::STATUS]);
    let r = |i: usize| Reader::new(&live[i].1);
    assert_eq!(p2::Spawn::read(&mut r(0)).unwrap(), spawn());
    assert_eq!(p2::Status::read(&mut r(4)).unwrap(), status());
    let mut meta = json!({});
    for i in [1, 2] {
        let (id, patch) = p2::read_entity_json(&mut r(i)).unwrap();
        assert_eq!(id, 7);
        p2::merge(&mut meta, patch, p2::tables(s::META).unwrap());
    }
    assert_eq!(meta, json!({"health": 9.5, "pose": "swimming"}));

    let mut bag = json!(null);
    for (ty, body) in of("panels") {
        if ty == s::INVENTORY2 {
            let patch = serde_json::from_slice(&body).unwrap();
            p2::merge(&mut bag, patch, p2::tables(ty).unwrap());
        }
    }
    assert_eq!(bag, inventories()[2]);
}

#[test]
fn effects_come_back() {
    let all = frames();
    let bytes = &all.iter().find(|f| f.0 == "effects").unwrap().1;
    let sent: Vec<_> = messages(bytes).map(Result::unwrap).collect();
    let types: Vec<u8> = sent.iter().map(|m| m.ty).collect();
    assert_eq!(types, [s::WORLDEVENT, s::BLAST, s::PARTICLES2]);
    let r = |i: usize| Reader::new(sent[i].body);
    assert_eq!(p2::read_world_events(&mut r(0)).unwrap(), world_events());
    assert_eq!(p2::Blast::read(&mut r(1)).unwrap(), blast());
    assert_eq!(p2::read_particles(&mut r(2)).unwrap(), particles());
    for (i, m) in sent.iter().enumerate() {
        let mut cut = Reader::new(&m.body[..m.body.len() - 1]);
        let err = match i {
            0 => p2::read_world_events(&mut cut).is_err(),
            1 => p2::Blast::read(&mut cut).is_err(),
            _ => p2::read_particles(&mut cut).is_err(),
        };
        assert!(err, "{i} cut short");
    }
}

/// What a message says, read as this release knows it.
fn read(ty: u8, r: &mut Reader<'_>) -> String {
    match ty {
        s::BLOCKEVENT => format!("{:?}", p2::read_block_events(r)),
        s::BLOCKS2 => format!("{:?}", p2::read_blocks(r)),
        s::TILES => format!("{:?}", p2::read_tiles(r)),
        s::CRACKS2 | s::LIDS => format!("{:?}", p2::read_marks(r)),
        s::COLUMNS_DONE => format!("{:?}", r.u16()),
        s::SPAWN2 => format!("{:?}", p2::Spawn::read(r)),
        s::STATUS => format!("{:?}", p2::Status::read(r)),
        s::WORLDEVENT => format!("{:?}", p2::read_world_events(r)),
        s::BLAST => format!("{:?}", p2::Blast::read(r)),
        s::PARTICLES2 => format!("{:?}", p2::read_particles(r)),
        _ => panic!("{ty}"),
    }
}

/// "Later additions" of `docs/protocol.md`: a message that got longer reads as before, and one that
/// ends where this release's does has nothing more, whatever follows it in the frame.
#[test]
fn messages_may_get_longer() {
    let all = frames();
    let mut seen = 0;
    for name in ["changes", "entities", "effects"] {
        let frame = &all.iter().find(|f| f.0 == name).unwrap().1;
        for m in messages(frame).map(Result::unwrap) {
            // (they grow in their json)
            if matches!(m.ty, s::META | s::EQUIP2) {
                continue;
            }
            let mut r = Reader::new(m.body);
            let known = read(m.ty, &mut r);
            assert!(!known.contains("Err("), "{}: {known}", m.ty);
            assert!(r.u8().is_err(), "{}: a later field is absent", m.ty);
            let longer = [m.body, &[0xab; 9]].concat();
            assert_eq!(read(m.ty, &mut Reader::new(&longer)), known, "{}", m.ty);
            seen += 1;
        }
    }
    assert_eq!(seen, 7 + 2 + 3);
    for (_, body) in &all[..4] {
        let longer = [&body[..], &[0xab; 9]].concat();
        let read = |b: &[u8]| format!("{:?}", p2::decode_column(b).unwrap());
        assert!(read(&longer) == read(body));
    }
    let (_, biomes) = &all[4];
    let longer = [&biomes[..], &[0xab; 9]].concat();
    assert_eq!(
        p2::decode_biomes(&longer).unwrap(),
        p2::decode_biomes(biomes).unwrap()
    );
}

/// More changes than one count holds.
#[test]
fn long_lists_are_split() {
    let lids: Vec<(Pos, u8)> = (0..70_000).map(|i| ([i, 0, 0], 1)).collect();
    let mut w = Writer::default();
    p2::write_lids(&mut w, &lids);
    let back: Vec<_> = messages(w.as_slice())
        .flat_map(|m| p2::read_marks(&mut Reader::new(m.unwrap().body)).unwrap())
        .collect();
    assert!(back == lids);
}
