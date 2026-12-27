//! What the world view tells about the world as a whole, on every version: column snapshots,
//! the dimension, the biome registry and the biome zoom seed (26.x with registry data:
//! `sim/modern/tests.rs`).

use super::tests::{engine, join};
use super::*;
use crate::{DimensionInfo, WorldView};
use bytes::Bytes;
use ghast_protocol::RawPacket;
use ghast_protocol::nbt::{AnonNbt, Compound, List, RawNbt, Tag};

const VERSIONS: &[GameVersion] = &[
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    #[cfg(feature = "v26_2")]
    GameVersion::V26_2,
    #[cfg(feature = "v26_3")]
    GameVersion::V26_3,
    #[cfg(feature = "v26_4")]
    GameVersion::V26_4,
];

/// `WorldView::column_snapshot` is what `raw_block` reads, on another thread too, and stays so
/// after the world changed.
#[test]
fn column_snapshots() {
    for &v in VERSIONS {
        let mut e = engine(v);
        join(&mut e);
        if v == GameVersion::V1_16_5 {
            // (The chunks of `join` are empty there.)
            let ground = crate::sim::test_chunks::v1_16_5_natural(-1, 0);
            e.sim.world_packet(&ground).unwrap();
        }
        let read = |w: &dyn WorldView, y: i32| -> Vec<u32> {
            (0..256)
                .map(|i| w.raw_block(-16 + (i & 15), y, i >> 4).unwrap())
                .collect()
        };
        let w: &dyn WorldView = &e.sim;
        assert!(w.column_snapshot(5, 5).is_none(), "{v:?}: not loaded");
        let s = w.column_snapshot(-1, 0).unwrap();
        let (min_y, height) = w.build_height().unwrap_or((0, 256));
        assert_eq!((s.min_y(), s.height()), (min_y, height), "{v:?}");
        let before: Vec<Vec<u32>> = (min_y..min_y + height).map(|y| read(w, y)).collect();
        assert!(before.iter().flatten().any(|&s| s != 0), "{v:?}: ground");
        e.sim.predict_air(-14, 63, 3);
        assert_ne!(read(&e.sim, 63), before[(63 - min_y) as usize], "{v:?}");
        let taken = std::thread::spawn(move || -> Vec<Vec<u32>> {
            let row = |y| (0..256).map(move |i| (i & 15, y, i >> 4));
            (min_y..min_y + height)
                .map(|y| {
                    row(y)
                        .map(|(x, y, z)| s.raw(x, y, z).unwrap().into())
                        .collect()
                })
                .collect()
        });
        assert!(taken.join().unwrap() == before, "{v:?}");
    }
}

fn fields(d: &DimensionInfo) -> (Option<&str>, i32, i32, bool, bool, f32, i32) {
    (
        d.type_name.as_deref(),
        d.min_y,
        d.height,
        d.has_skylight,
        d.has_ceiling,
        d.ambient_light,
        d.sea_level,
    )
}

/// 1.8.9 and 1.12.2: the dimension by its number, the vanilla biomes.
#[test]
fn numbered_dimensions() {
    fn check(v: GameVersion, login: RawPacket, respawn: impl Fn(i32) -> RawPacket) {
        let mut e = engine(v);
        let w: &dyn WorldView = &e.sim;
        assert_eq!((w.dimension_info(), w.biome_registry().len()), (None, 0));
        e.sim.world_packet(&login).unwrap();
        let nether = (Some("minecraft:the_nether"), 0, 256, false, true, 0.1, 63);
        let end = (Some("minecraft:the_end"), 0, 256, false, false, 0.0, 63);
        let overworld = (Some("minecraft:overworld"), 0, 256, true, false, 0.0, 63);
        let now = |e: &Engine<Box<dyn Sim>>| e.sim.dimension_info();
        assert_eq!(fields(&now(&e).unwrap()), nether, "{v:?}");
        for (id, want) in [(1, end), (0, overworld)] {
            e.sim.world_packet(&respawn(id)).unwrap();
            assert_eq!(fields(&now(&e).unwrap()), want, "{v:?}");
        }
        e.sim.world_packet(&respawn(7)).unwrap();
        assert_eq!(now(&e), None, "{v:?}: no vanilla dimension");
        let w: &dyn WorldView = &e.sim;
        assert_eq!(w.biome_zoom_seed(), None);
        let biomes = w.biome_registry();
        assert!(biomes.len() > 50, "{v:?}: {}", biomes.len());
        for b in &biomes {
            assert_eq!(b.name.strip_prefix("minecraft:"), w.biome_name(b.id));
            assert_eq!(b.data, None);
        }
        assert!(
            biomes
                .iter()
                .any(|b| b.id == 1 && b.name == "minecraft:plains")
        );
    }
    {
        use ghast_protocol::v1_8::play::clientbound as cb;
        let login = cb::Login {
            entity_id: 7,
            game_mode: 0,
            dimension: -1,
            difficulty: 0,
            max_players: 20,
            level_type: "default".into(),
            reduced_debug_info: false,
        };
        check(
            GameVersion::V1_8_9,
            RawPacket::from_packet(&login).unwrap(),
            |dimension| {
                RawPacket::from_packet(&cb::Respawn {
                    dimension,
                    difficulty: 0,
                    gamemode: 0,
                    level_type: "default".into(),
                })
                .unwrap()
            },
        );
    }
    use ghast_protocol::v1_12_2::play::clientbound as cb;
    let login = cb::Login {
        entity_id: 7,
        game_mode: 0,
        dimension: -1,
        difficulty: 0,
        max_players: 20,
        level_type: "default".into(),
        reduced_debug_info: false,
    };
    check(
        GameVersion::V1_12_2,
        RawPacket::from_packet(&login).unwrap(),
        |dimension| {
            RawPacket::from_packet(&cb::Respawn {
                dimension,
                difficulty: 0,
                gamemode: 0,
                level_type: "default".into(),
            })
            .unwrap()
        },
    );
}

/// 1.16.5: the dimension type of the join or the last respawn, named by the join packet's
/// codec; the codec's biomes, a server's own ones among them.
#[test]
fn codec_of_1_16_5() {
    use ghast_protocol::v1_16_5::play::clientbound as cb;
    let compound = |e: &[(&str, Tag)]| {
        let entries = e.iter().map(|(k, v)| (k.to_string(), v.clone()));
        Tag::Compound(Compound(entries.collect()))
    };
    let string = |s: &str| Tag::String(s.into());
    // A named root: the type, an empty name, the payload.
    let root = |t: &Tag| {
        let unnamed = AnonNbt::from_tag(t).unwrap();
        let mut b = unnamed.as_bytes().to_vec();
        b.splice(1..1, [0, 0]);
        RawNbt::from_bytes(Bytes::from(b)).unwrap()
    };
    let registry = |entries: &[(&str, i32, &Tag)]| {
        let items = entries.iter().map(|(name, id, element)| {
            compound(&[
                ("name", string(name)),
                ("id", Tag::Int(*id)),
                ("element", (*element).clone()),
            ])
        });
        let items: Vec<Tag> = items.collect();
        let list = Tag::List(List {
            elem_type: 10,
            items,
        });
        compound(&[("type", string("x")), ("value", list)])
    };
    let dimension = |sky, ceiling, light| {
        [
            ("has_skylight", Tag::Byte(sky)),
            ("has_ceiling", Tag::Byte(ceiling)),
            ("ambient_light", Tag::Float(light)),
            ("effects", string("minecraft:overworld")),
        ]
    };
    let overworld = dimension(1, 0, 0.0);
    let mut nether = dimension(0, 1, 0.1);
    let (plains, own) = (
        compound(&[("precipitation", string("rain"))]),
        compound(&[("precipitation", string("snow")), ("x", Tag::Int(3))]),
    );
    let codec = compound(&[
        (
            "minecraft:dimension_type",
            registry(&[
                ("minecraft:overworld", 0, &compound(&overworld)),
                ("x:deep", 9, &compound(&nether)),
            ]),
        ),
        (
            "minecraft:worldgen/biome",
            registry(&[("minecraft:plains", 1, &plains), ("x:frozen", 200, &own)]),
        ),
    ]);
    let mut e = engine(GameVersion::V1_16_5);
    let w: &dyn WorldView = &e.sim;
    assert_eq!((w.dimension_info(), w.biome_zoom_seed()), (None, None));
    assert!(w.biome_registry().is_empty());
    let login = cb::Login {
        entity_id: 7,
        is_hardcore: false,
        game_mode: 0,
        previous_game_mode: 255,
        world_names: vec!["a:one".into(), "a:two".into()],
        dimension_codec: root(&codec),
        dimension: root(&compound(&overworld)),
        world_name: "a:one".into(),
        hashed_seed: 77,
        max_players: 20,
        view_distance: 8,
        reduced_debug_info: false,
        enable_respawn_screen: true,
        is_debug: false,
        is_flat: false,
    };
    let login = RawPacket::from_packet(&login).unwrap();
    e.sim.world_packet(&login).unwrap();
    let w: &dyn WorldView = &e.sim;
    let d = w.dimension_info().unwrap();
    let want = (Some("minecraft:overworld"), 0, 256, true, false, 0.0, 63);
    assert_eq!(fields(&d), want);
    assert_eq!(d.data, Some(compound(&overworld)));
    assert_eq!(w.biome_zoom_seed(), Some(77));
    let respawn = |world: &str, dimension: &[(&str, Tag)], hashed_seed| {
        RawPacket::from_packet(&cb::Respawn {
            dimension: root(&compound(dimension)),
            world_name: world.into(),
            hashed_seed,
            gamemode: 0,
            previous_gamemode: 0,
            is_debug: false,
            is_flat: false,
            copy_metadata: false,
        })
        .unwrap()
    };
    // The fields in another order.
    nether.reverse();
    let packet = respawn("a:two", &nether, -5);
    e.sim.world_packet(&packet).unwrap();
    let d = e.sim.dimension_info().unwrap();
    let want = (Some("x:deep"), 0, 256, false, true, 0.1, 63);
    assert_eq!(fields(&d), want);
    assert_eq!(e.sim.biome_zoom_seed(), Some(-5));
    // A type the codec does not list has no name.
    let packet = respawn("a:one", &dimension(1, 1, 0.5), 6);
    e.sim.world_packet(&packet).unwrap();
    let d = e.sim.dimension_info().unwrap();
    assert_eq!(fields(&d), (None, 0, 256, true, true, 0.5, 63));
    let biomes = e.sim.biome_registry();
    let got: Vec<_> = biomes.iter().map(|b| (b.id, &*b.name, &b.data)).collect();
    let (plains, own) = (Some(plains), Some(own));
    assert_eq!(
        got,
        [(1, "minecraft:plains", &plains), (200, "x:frozen", &own)]
    );
}
