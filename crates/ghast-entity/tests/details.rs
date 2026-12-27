//! What a picture of the entities needs beyond their places, on every version: entity data by name
//! (26.x against the oracle's dump of the jars, `tests/golden/<version>/entity_data_names.jsonl.gz`),
//! the data of worn items, health and its maximum, and the whole of the tab list.

mod common;

use std::io::Read as _;
use std::path::PathBuf;

use common::W;
use ghast_entity::{Config, DataValue, EntityType, EquipmentSlot, MetaValue};
use serde_json::Value;

/// The dump of one version (`None` and a note when the file is missing).
fn golden(version: &str) -> Option<Vec<Value>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../tests/golden/{version}/entity_data_names.jsonl.gz"
    ));
    let Ok(file) = std::fs::File::open(&path) else {
        eprintln!("skipped: {} not found", path.display());
        return None;
    };
    let mut text = String::new();
    flate2::read::GzDecoder::new(file)
        .read_to_string(&mut text)
        .unwrap();
    Some(
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect(),
    )
}

/// The name minecraft-data gives an accessor constant.
fn field_name(constant: &str) -> String {
    match constant {
        "DATA_TRUSTED_ID_0" => return "trusted_0".into(),
        "DATA_TRUSTED_ID_1" => return "trusted_1".into(),
        "DATA_VILLAGER_DATA_FINALIZED" => return "villager_finalized".into(),
        _ => {}
    }
    let n = constant.strip_prefix("DATA_").unwrap_or(constant);
    let n = n.strip_prefix("ID_").unwrap_or(n);
    n.strip_suffix("_ID").unwrap_or(n).to_lowercase()
}

/// A small value of a 26.x serializer.
fn value(w: W, serializer: u64) -> W {
    match serializer {
        0 | 8 => w.u8(1),
        1 | 2 | 12 | 14 | 15 | 19 => w.varint(1),
        3 => w.f32(1.5),
        4 => w.str("s"),
        5 => w.bytes(&[8, 0, 1, b'x']),
        6 => w.u8(1).bytes(&[8, 0, 1, b'x']),
        9 | 39 => w.f32(1.0).f32(2.0).f32(3.0),
        10 => w.i64(0),
        18 => w.varint(2).varint(5).varint(3),
        20 => w.varint(2),
        34 => w.varint(1),
        40 => w.f32(0.0).f32(0.0).f32(0.0).f32(1.0),
        41 => w.bytes(&[0; 8]),
        _ => w.varint(0),
    }
}

/// The registry or the constants a 26.x number stands for, by its serializer's name.
fn enum_kind(serializer: &str) -> Option<&'static str> {
    Some(match serializer {
        "CAT_VARIANT" => "minecraft:cat_variant",
        "CAT_SOUND_VARIANT" => "minecraft:cat_sound_variant",
        "COW_VARIANT" => "minecraft:cow_variant",
        "COW_SOUND_VARIANT" => "minecraft:cow_sound_variant",
        "WOLF_VARIANT" => "minecraft:wolf_variant",
        "WOLF_SOUND_VARIANT" => "minecraft:wolf_sound_variant",
        "FROG_VARIANT" => "minecraft:frog_variant",
        "PIG_VARIANT" => "minecraft:pig_variant",
        "PIG_SOUND_VARIANT" => "minecraft:pig_sound_variant",
        "CHICKEN_VARIANT" => "minecraft:chicken_variant",
        "CHICKEN_SOUND_VARIANT" => "minecraft:chicken_sound_variant",
        "ZOMBIE_NAUTILUS_VARIANT" => "minecraft:zombie_nautilus_variant",
        // The first constant of each.
        "SNIFFER_STATE" => "idling",
        "ARMADILLO_STATE" | "COPPER_GOLEM_STATE" => "idle",
        "WEATHERING_COPPER_STATE" => "unaffected",
        "HUMANOID_ARM" => "left",
        "DYE_COLOR" => "white",
        _ => return None,
    })
}

macro_rules! modern {
    ($test:ident, $m:ident, $version:literal) => {
        mod $test {
            use super::*;
            use ghast_entity::$m::Tracker;
            use ghast_protocol::$m::play::clientbound::id;

            fn spawn(t: &mut Tracker, eid: i32, ty: i32) {
                let w = W::new().varint(eid).uuid(0x1000 + eid as u128).varint(ty);
                let w = w.f64(0.5).f64(64.0).f64(0.5).bytes(&[0; 4]).varint(0);
                t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap();
            }

            fn ty(name: &str) -> i32 {
                i32::from(ghast_data::$m::entity_by_name(name).unwrap().id)
            }

            /// Every index of every type has the name of the constant that defines it, and a
            /// value in its form.
            #[test]
            fn every_field_of_every_type() {
                let Some(lines) = golden($version) else {
                    return;
                };
                let serializers: Vec<&Value> =
                    (lines.iter().filter(|l| l["type"] == "serializer")).collect();
                let serializer = |id: &Value| {
                    let s = serializers.iter().find(|s| s["id"] == *id);
                    s.unwrap()["name"].as_str().unwrap()
                };
                let mut fields = 0;
                let mut t = Tracker::new(Config::default().with_player_list(false));
                for l in lines.iter().filter(|l| l["type"] == "entity_data") {
                    let name = l["name"].as_str().unwrap();
                    let eid = 100 + l["id"].as_i64().unwrap() as i32;
                    spawn(&mut t, eid, eid - 100);
                    let mut w = W::new().varint(eid);
                    for f in l["fields"].as_array().unwrap() {
                        let s = f[1].as_u64().unwrap();
                        w = w.u8(f[0].as_u64().unwrap() as u8).varint(s as i32);
                        w = value(w, s);
                    }
                    t.apply(&w.u8(0xff).raw(id::ENTITY_METADATA)).unwrap();
                    let e = t.get(eid).unwrap_or_else(|| panic!("{name}"));
                    let data = e.named_data();
                    let want = l["fields"].as_array().unwrap();
                    assert_eq!(data.len(), want.len(), "{name}");
                    for ((n, v), f) in data.iter().zip(want) {
                        assert_eq!(*n, field_name(f[3].as_str().unwrap()), "{name}");
                        let s = serializer(&f[1]);
                        match v {
                            DataValue::Registry(r, 0) => assert_eq!(enum_kind(s), Some(*r)),
                            DataValue::Name("sleeping") => assert_eq!(s, "POSE"),
                            DataValue::Name(n) => assert_eq!(enum_kind(s), Some(*n)),
                            DataValue::Raw(_) => assert!(
                                matches!(
                                    s,
                                    "PARTICLE"
                                        | "PARTICLES"
                                        | "PAINTING_VARIANT"
                                        | "OPTIONAL_GLOBAL_POS"
                                        | "RESOLVABLE_PROFILE"
                                ),
                                "{name} {n}: {s}"
                            ),
                            _ => assert_eq!(enum_kind(s), None, "{name} {n}: {s}"),
                        }
                        fields += 1;
                    }
                }
                assert!(fields > 2500, "{fields}");
            }

            /// The components of worn items stay only when they are asked for, slot by slot.
            #[test]
            fn components_of_worn_items() {
                // Item 7 with `damage` 3 (component 3) on the head, item 8 as it is in the hand.
                let worn = |eid, damaged: bool| {
                    let w = W::new().varint(eid).u8(0x80).varint(1).varint(8).varint(0).varint(0);
                    let w = w.u8(5).varint(1).varint(7);
                    let w = if damaged {
                        w.varint(1).varint(0).varint(3).varint(3)
                    } else {
                        w.varint(0).varint(0)
                    };
                    w.raw(id::ENTITY_EQUIPMENT)
                };
                for on in [false, true] {
                    let mut t = Tracker::new(Config::default().with_item_data(on));
                    spawn(&mut t, 5, ty("zombie"));
                    t.apply(&worn(5, true)).unwrap();
                    let e = t.get(5).unwrap();
                    let head = e.equipment_in(EquipmentSlot::Head).unwrap();
                    assert_eq!((head.id, head.count), (7, 1));
                    assert!(head.nbt.is_none());
                    let c = e.equipment_components(EquipmentSlot::Head);
                    assert_eq!(c.is_some(), on);
                    if let Some(c) = c {
                        assert_eq!(c.get(3).unwrap()[..], [3]);
                    }
                    assert!(e.equipment_components(EquipmentSlot::MainHand).is_none());
                    assert_eq!(e.equipment_in(EquipmentSlot::MainHand).unwrap().id, 8);
                    assert!(e.equipment_in(EquipmentSlot::Saddle).is_none());
                    // Another helmet, without any.
                    t.apply(&worn(5, false)).unwrap();
                    let e = t.get(5).unwrap();
                    assert!(e.equipment_components(EquipmentSlot::Head).is_none());
                }
            }

            #[test]
            fn dropped_items_and_health() {
                let config = Config::default().with_player_list(false);
                for on in [false, true] {
                    let mut t = Tracker::new(config.with_max_health(on));
                    spawn(&mut t, 5, ty("item"));
                    let meta = |eid, w: fn(W) -> W| {
                        w(W::new().varint(eid)).u8(0xff).raw(id::ENTITY_METADATA)
                    };
                    let item = |w: W| {
                        let w = w.u8(8).varint(7).varint(2).varint(9);
                        w.varint(1).varint(0).varint(3).varint(3)
                    };
                    t.apply(&meta(5, item)).unwrap();
                    let e = t.get(5).unwrap();
                    let s = e.item_stack().unwrap();
                    assert_eq!((s.id, s.count), (9, 2));
                    assert_eq!(s.components.get(3).unwrap()[..], [3]);
                    assert!(e.item().is_none() && e.health().is_none() && e.max_health().is_none());

                    spawn(&mut t, 6, ty("horse"));
                    t.apply(&meta(6, |w| w.u8(9).varint(3).f32(12.5))).unwrap();
                    // 15 + 5, then + 50 %, among others.
                    let key = ghast_protocol::$m::play::clientbound::EntityUpdateAttributesPropertiesKey::GENERIC_MAX_HEALTH.0;
                    let w = W::new().varint(6).varint(2);
                    let w = w.varint(0).f64(3.0).varint(0);
                    let w = w.varint(key).f64(15.0).varint(2);
                    let w = w.str("a:a").f64(0.5).varint(1).str("a:b").f64(5.0).varint(0);
                    t.apply(&w.raw(id::ENTITY_UPDATE_ATTRIBUTES)).unwrap();
                    let e = t.get(6).unwrap();
                    assert_eq!(e.health(), Some(12.5));
                    assert_eq!(e.max_health(), Some(if on { 30.0 } else { 20.0 }));
                }
            }

            #[test]
            fn the_whole_tab_list() {
                let mut t = Tracker::new(Config::default());
                let r0 = t.players_revision();
                let u = uuid::Uuid::from_u128(7);
                // Everything but the chat session.
                let w = W::new().u8(0b1111_1101).varint(1).uuid(7);
                let w = w.str("Ann").varint(0).varint(1).bool(true).varint(42);
                let w = w.bool(true).bytes(&[8, 0, 1, b'A']).varint(-3).bool(false);
                t.apply(&w.raw(id::PLAYER_INFO)).unwrap();
                let p = t.player_info(&u).unwrap();
                assert_eq!((&*p.name, p.game_mode, p.ping), ("Ann", 1, 42));
                assert!(p.listed && !p.show_hat);
                assert_eq!(p.list_order, -3);
                assert_eq!(p.display_name_component().unwrap().to_json(), "\"A\"");
                let r1 = t.players_revision();
                assert_ne!(r0, r1);
                // A new entry shows its hat.
                let w = W::new().u8(1).varint(1).uuid(8).str("Bob").varint(0);
                t.apply(&w.raw(id::PLAYER_INFO)).unwrap();
                let p = t.player_info(&uuid::Uuid::from_u128(8)).unwrap();
                assert!(p.show_hat && p.display_name_component().is_none());
                let r2 = t.players_revision();
                assert_ne!(r1, r2);
                t.apply(&W::new().varint(1).uuid(7).raw(id::PLAYER_REMOVE))
                    .unwrap();
                assert!(t.player_info(&u).is_none());
                assert_ne!(t.players_revision(), r2);
                assert_ne!(Tracker::new(Config::default()).players_revision(), r0);
            }
        }
    };
}

modern!(v26_1_details, v26_1, "26.1");
modern!(v26_2_details, v26_2, "26.2");
modern!(v26_3_details, v26_3, "26.3");
modern!(v26_4_details, v26_4, "26.4");

macro_rules! legacy {
    ($name:ident, $m:ident, $p:ident, $attributes:ident, $key:literal, $spawn:expr, $slot:expr) => {
        /// A horse's maximum health, an item on the head with its NBT, the tab list.
        #[test]
        fn $name() {
            use ghast_entity::$m::Tracker;
            use ghast_protocol::$p::play::clientbound::id;
            for on in [false, true] {
                let mut t = Tracker::new(Config::default().with_max_health(on));
                assert_eq!(t.wants(id::$attributes), on);
                let spawn: fn(W) -> W = $spawn;
                t.apply(&spawn(W::new().varint(5)).raw(id::SPAWN_ENTITY_LIVING))
                    .unwrap();
                let w = W::new().varint(5).i32(2);
                let w = w.str("generic.other").f64(1.0).varint(0);
                let w = w.str($key).f64(15.0).varint(2);
                let w = w.uuid(1).f64(0.5).i8(1).uuid(2).f64(5.0).i8(0);
                t.apply(&w.raw(id::$attributes)).unwrap();
                let e = t.get(5).expect("a horse");
                assert_eq!(e.max_health(), Some(if on { 30.0 } else { 20.0 }));
                let slot: fn(W) -> W = $slot;
                let w = slot(W::new().varint(5));
                // A named root compound without entries.
                t.apply(&w.bytes(&[10, 0, 0, 0]).raw(id::ENTITY_EQUIPMENT))
                    .unwrap();
                let e = t.get(5).unwrap();
                let head = e.equipment_in(EquipmentSlot::Head).expect("a helmet");
                assert_eq!((head.id, head.count), (7, 1));
                assert_eq!(head.nbt.as_deref(), Some(&[10, 0, 0, 0][..]));
                assert!(e.equipment_in(EquipmentSlot::MainHand).is_none());
                assert!(e.equipment_in(EquipmentSlot::Saddle).is_none());
                let r = t.players_revision();
                t.apply(&common::player_add(7, "Ann", false).raw(id::PLAYER_INFO))
                    .unwrap();
                assert_ne!(t.players_revision(), r);
                let p = t.player_info(&uuid::Uuid::from_u128(7)).unwrap();
                let name = p.display_name_component().unwrap();
                assert_eq!(name.to_json(), "{\"text\":\"Bob\"}");
                assert!(p.show_hat);
            }
        }
    };
}

legacy!(
    details_1_8,
    v1_8,
    v1_8,
    UPDATE_ATTRIBUTES,
    "generic.maxHealth",
    |w| w.u8(100).i32(0).i32(0).i32(0).bytes(&[0; 9]).u8(0x7f),
    |w| w.i16(4).i16(7).i8(1).i16(0)
);
legacy!(
    details_1_12,
    v1_12,
    v1_12_2,
    ENTITY_UPDATE_ATTRIBUTES,
    "generic.maxHealth",
    |w| {
        let w = w.uuid(5).varint(100).f64(0.0).f64(0.0).f64(0.0);
        w.bytes(&[0; 9]).u8(0xff)
    },
    |w| w.varint(5).i16(7).i8(1).i16(0)
);
legacy!(
    details_1_16_5,
    v1_16_5,
    v1_16_5,
    ENTITY_UPDATE_ATTRIBUTES,
    "minecraft:generic.max_health",
    |w| {
        let w = w.uuid(5).varint(33).f64(0.0).f64(0.0).f64(0.0);
        w.bytes(&[0; 9])
    },
    |w| w.u8(5).bool(true).varint(7).i8(1)
);

/// Names through the packets of 1.8.9: a command block minecart and a player.
#[test]
fn named_data_from_1_8_packets() {
    use ghast_entity::v1_8::Tracker;
    use ghast_protocol::v1_8::play::clientbound::id;
    let mut t = Tracker::new(Config::default());
    let object = |eid, ty: i8, data: i32| {
        let w = W::new().varint(eid).i8(ty).i32(0).i32(0).i32(0).i8(0).i8(0);
        w.i32(data).i16(0).i16(0).i16(0).raw(id::SPAWN_ENTITY)
    };
    t.apply(&object(4, 10, 6)).unwrap();
    // `type << 5 | index`: 4 string, 0 byte, 2 int.
    let w = W::new().varint(4);
    let w = w.u8(4 << 5 | 23).str("say hi");
    let w = w.u8(4 << 5 | 24).str("{\"text\":\"done\"}");
    let w = w.u8(2 << 5 | 20).i32(1 | 2 << 12).u8(22).i8(1).u8(0x7f);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    let e = t.get(4).unwrap();
    assert_eq!(e.entity_type(), EntityType::LegacyObject(10));
    let data = e.named_data();
    assert_eq!(data[0], ("command_name", DataValue::Str("say hi")));
    let ("last_output", DataValue::Text(c)) = &data[1] else {
        panic!("{data:?}")
    };
    assert_eq!(c.to_json(), "{\"text\":\"done\"}");
    assert_eq!(
        data[2],
        ("custom_display_block", DataValue::Block(1 << 4 | 2))
    );
    assert!(matches!(e.metadata().get(23), Some(MetaValue::String(_))));
}
