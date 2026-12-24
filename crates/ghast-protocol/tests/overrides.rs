//! Places where the generated code follows vanilla instead of minecraft-data
//! (configured in `codegen/protocol/src/main.rs`, `VersionSpec::presence`).
// Every test needs a version feature (and 1.16.5's alone uses no `Bytes`).
#![cfg_attr(
    not(any(
        feature = "v1_8",
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )),
    allow(unused_imports)
)]

use bytes::{Bytes, BytesMut};
use ghast_protocol::Encode;
use ghast_protocol::codec::decode_exact;

/// 1.8.9 spawn object: the velocity follows iff `objectData > 0`.
#[cfg(feature = "v1_8")]
#[test]
fn v1_8_spawn_entity_velocity_iff_data_positive() {
    use ghast_protocol::EncodeError;
    use ghast_protocol::v1_8::play::clientbound::{ClientboundPlayPacket, SpawnEntity, id};
    use ghast_protocol::v1_8::types::Vec3i16;
    use ghast_protocol::{DecodeError, PacketSet, RawPacket};

    let base = |object_data, velocity| SpawnEntity {
        entity_id: 300,
        r#type: 70,
        x: -32,
        y: 2048,
        z: 64,
        pitch: 0,
        yaw: -128,
        object_data,
        velocity,
    };
    // entityId 300 = ac 02, type 70, x, y, z, pitch, yaw, then objectData.
    let head: &[u8] = &[
        0xac, 0x02, 0x46, 0xff, 0xff, 0xff, 0xe0, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x40,
        0x00, 0x80,
    ];
    let cases: Vec<(i32, Option<Vec3i16>, Vec<u8>)> = vec![
        (-1, None, vec![0xff, 0xff, 0xff, 0xff]),
        (i32::MIN, None, vec![0x80, 0x00, 0x00, 0x00]),
        (0, None, vec![0x00, 0x00, 0x00, 0x00]),
        (
            1,
            Some(Vec3i16 {
                x: -1,
                y: 0,
                z: 32767,
            }),
            vec![0x00, 0x00, 0x00, 0x01, 0xff, 0xff, 0x00, 0x00, 0x7f, 0xff],
        ),
        (
            5,
            Some(Vec3i16 {
                x: 1,
                y: -2,
                z: 800,
            }),
            vec![0x00, 0x00, 0x00, 0x05, 0x00, 0x01, 0xff, 0xfe, 0x03, 0x20],
        ),
    ];
    for (data, velocity, tail) in cases {
        let p = base(data, velocity);
        let mut w = BytesMut::new();
        p.encode(&mut w).unwrap();
        let mut want = head.to_vec();
        want.extend_from_slice(&tail);
        assert_eq!(&w[..], &want[..], "objectData {data}");
        assert_eq!(
            decode_exact::<SpawnEntity>(&Bytes::from(want.clone())).unwrap(),
            p,
            "objectData {data}"
        );
        // Strict: one extra byte is rejected, one byte short is an error.
        let mut longer = want.clone();
        longer.push(0);
        assert!(decode_exact::<SpawnEntity>(&Bytes::from(longer)).is_err());
        want.pop();
        assert!(decode_exact::<SpawnEntity>(&Bytes::from(want)).is_err());
    }
    // A negative objectData followed by velocity bytes is 6 trailing bytes, not a velocity.
    let mut bytes = head.to_vec();
    bytes.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0, 1, 0, 2, 0, 3]);
    assert!(matches!(
        decode_exact::<SpawnEntity>(&Bytes::from(bytes.clone())),
        Err(DecodeError::TrailingBytes(6))
    ));
    // Same through the packet-set dispatch used by the client.
    let raw = RawPacket::new(id::SPAWN_ENTITY, Bytes::from(bytes));
    assert!(matches!(
        ClientboundPlayPacket::decode_raw(&raw),
        Err(DecodeError::TrailingBytes(6))
    ));
    let mut ok = head.to_vec();
    ok.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    let raw = RawPacket::new(id::SPAWN_ENTITY, Bytes::from(ok));
    assert_eq!(
        ClientboundPlayPacket::decode_raw(&raw).unwrap(),
        ClientboundPlayPacket::SpawnEntity(base(-1, None))
    );
    // Encoding refuses a velocity the discriminant says is absent, and vice versa.
    let mut w = BytesMut::new();
    let bad = base(-1, Some(Vec3i16 { x: 0, y: 0, z: 0 }));
    assert!(matches!(
        bad.encode(&mut w),
        Err(EncodeError::SwitchMismatch(_))
    ));
    let mut w = BytesMut::new();
    assert!(matches!(
        base(7, None).encode(&mut w),
        Err(EncodeError::SwitchMismatch(_))
    ));
}

/// 1.16.5 always carries the velocity (not a switch at all).
#[cfg(feature = "v1_16_5")]
#[test]
fn v1_16_5_spawn_entity_velocity_always_present() {
    use ghast_protocol::types::Uuid;
    use ghast_protocol::v1_16_5::play::clientbound::SpawnEntity;
    use ghast_protocol::v1_16_5::types::Vec3i16;

    for object_data in [-1, 0, 5] {
        let p = SpawnEntity {
            entity_id: 1,
            object_uuid: Uuid::from_u128(7),
            r#type: 2,
            x: 0.5,
            y: 64.0,
            z: -0.5,
            pitch: 0,
            yaw: 0,
            object_data,
            velocity: Vec3i16 { x: 1, y: 2, z: 3 },
        };
        let mut w = BytesMut::new();
        p.encode(&mut w).unwrap();
        // 1 + 16 + 1 + 24 + 2 + 4 + 6 bytes
        assert_eq!(w.len(), 54);
        assert_eq!(&w[w.len() - 6..], &[0, 1, 0, 2, 0, 3]);
        assert_eq!(decode_exact::<SpawnEntity>(&w.freeze()).unwrap(), p);
    }
}

/// 26.1 / 26.2 path debug data: vanilla writes the targets before the open and closed sets
/// (minecraft-data lists them last); 26.3 moved them last (26.4 keeps that order: p777's type).
#[cfg(any(feature = "v26_1", feature = "v26_2", feature = "v26_3"))]
#[test]
fn path_debug_data_target_order() {
    // One node: x, y, z i32, walked distance and cost malus f32, closed, type VarInt, f f32.
    let node_bytes: &[u8] = &[
        0, 0, 0, 1, 0xff, 0xff, 0xff, 0xc4, 0, 0, 0, 2, 0x3f, 0x80, 0, 0, 0, 0, 0, 0, 1, 2, 0x40,
        0, 0, 0,
    ];
    #[cfg(any(feature = "v26_1", feature = "v26_2"))]
    {
        use ghast_protocol::defs::p775::types::{Node, NodeType, PathDebugData, Vec3i32};
        let node = Node {
            position: Vec3i32 { x: 1, y: -60, z: 2 },
            walked_distance: 1.0,
            cost_malus: 0.0,
            closed: true,
            r#type: NodeType::WALKABLE,
            f: 2.0,
        };
        let d = PathDebugData {
            open_set: vec![],
            closed_set: vec![],
            target_nodes: vec![node],
        };
        let mut w = BytesMut::new();
        d.encode(&mut w).unwrap();
        let mut want = vec![1u8];
        want.extend_from_slice(node_bytes);
        want.extend_from_slice(&[0, 0]);
        assert_eq!(&w[..], &want[..]);
        assert_eq!(decode_exact::<PathDebugData>(&Bytes::from(want)), Ok(d));
    }
    #[cfg(feature = "v26_3")]
    {
        use ghast_protocol::defs::p775::types::{Node, NodeType, Vec3i32};
        use ghast_protocol::defs::p777::types::PathDebugData;
        let node = Node {
            position: Vec3i32 { x: 1, y: -60, z: 2 },
            walked_distance: 1.0,
            cost_malus: 0.0,
            closed: true,
            r#type: NodeType::WALKABLE,
            f: 2.0,
        };
        let d = PathDebugData {
            open_set: vec![],
            closed_set: vec![],
            target_nodes: vec![node],
        };
        let mut w = BytesMut::new();
        d.encode(&mut w).unwrap();
        let mut want = vec![0u8, 0, 1];
        want.extend_from_slice(node_bytes);
        assert_eq!(&w[..], &want[..]);
        assert_eq!(decode_exact::<PathDebugData>(&Bytes::from(want)), Ok(d));
    }
}

/// 26.x inline painting variant (`PaintingVariant.DIRECT_STREAM_CODEC`): VarInt width and
/// height (minecraft-data has two i32). The bytes are the variant of a `set_entity_data` the
/// real 26.1 client's codec wrote in the oracle dump (`tests/golden/26.1/entity_boxes.jsonl.gz`:
/// entity 100, entry 9, serializer 34, holder 0): 13 × 2 blocks, asset id
/// `minecraft:oracle_2`, no title, no author.
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#[test]
fn painting_variant_size_is_varint() {
    use ghast_protocol::defs::p775::types::EntityMetadataPaintingVariant;
    let mut want = vec![0x0d, 0x02, 0x12];
    want.extend_from_slice(b"minecraft:oracle_2");
    want.extend_from_slice(&[0, 0]);
    let v = decode_exact::<EntityMetadataPaintingVariant>(&Bytes::from(want.clone())).unwrap();
    assert_eq!((v.width, v.height), (13, 2));
    assert!(v.title.is_none() && v.author.is_none());
    let mut w = BytesMut::new();
    v.encode(&mut w).unwrap();
    assert_eq!(&w[..], &want[..]);
}

/// Decodes one item component in all four 26.x versions: the wire bytes must be read to the
/// end (by `Decode` and by the structural skip) and written back unchanged. `ids` are the
/// component's type ids in 26.1 - 26.4; returns the value as 26.1 decodes it.
#[cfg(all(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
fn component_in_every_26(
    ids: [u8; 4],
    body: &[u8],
) -> ghast_protocol::defs::p775::types::SlotComponentData {
    use ghast_protocol::Reader;
    macro_rules! check {
        ($p:ident, $id:expr) => {{
            use ghast_protocol::defs::$p::types::SlotComponent;
            let mut want = vec![$id];
            want.extend_from_slice(body);
            let bytes = Bytes::from(want.clone());
            let mut r = Reader::new(&bytes);
            SlotComponent::skip(&mut r).unwrap();
            assert_eq!(r.remaining(), 0, "skip in {}", stringify!($p));
            let v = decode_exact::<SlotComponent>(&bytes)
                .unwrap_or_else(|e| panic!("{}: {e}", stringify!($p)));
            let mut w = BytesMut::new();
            v.encode(&mut w).unwrap();
            assert_eq!(&w[..], &want[..], "encode in {}", stringify!($p));
            v.data
        }};
    }
    let v = check!(p775, ids[0]);
    check!(p776, ids[1]);
    check!(p777, ids[2]);
    check!(p778, ids[3]);
    v
}

/// `StatePropertiesPredicate.RangedMatcher`: both bounds of a property range are optional
/// strings; an absent one is the empty string here.
#[cfg(all(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#[test]
fn block_property_range_bounds_are_optional() {
    use ghast_protocol::defs::p775::types::{ItemBlockPropertyValue, SlotComponentData};
    for (wire, min, max) in [
        (&b"\x01\x012\x01\x017"[..], "2", "7"),
        (&b"\x01\x012\x00"[..], "2", ""),
        (&b"\x00\x01\x017"[..], "", "7"),
        (&b"\x00\x00"[..], "", ""),
    ] {
        // One predicate: any block, one property `age` with a range, no NBT, no components.
        let mut body = b"\x01\x00\x01\x01\x03age\x00".to_vec();
        body.extend_from_slice(wire);
        body.extend_from_slice(&[0, 0, 0]);
        let SlotComponentData::CanBreak(c) = component_in_every_26([15; 4], &body) else {
            panic!("not can_break");
        };
        let property = &c.predicates[0].properties.as_ref().unwrap()[0];
        let ItemBlockPropertyValue::False(range) = &property.value else {
            panic!("not a range");
        };
        assert_eq!((&*range.min_value, &*range.max_value), (min, max));
    }
}

/// `BlockPredicate`: the NBT of a block entity follows a presence bool.
#[cfg(all(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#[test]
fn block_predicate_nbt_has_a_presence_bool() {
    use ghast_protocol::defs::p775::types::SlotComponentData;
    let body = b"\x01\x00\x00\x01\x0a\x01\x00\x01a\x05\x00\x00\x00";
    let SlotComponentData::CanPlaceOn(c) = component_in_every_26([14; 4], body) else {
        panic!("not can_place_on");
    };
    let nbt = c.predicates[0].nbt.as_ref().unwrap();
    assert_eq!(&nbt.as_bytes()[..], b"\x0a\x01\x00\x01a\x05\x00");
}

/// `Filterable<Component>`: the filtered text of a written book page follows a presence bool.
#[cfg(all(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#[test]
fn written_book_filtered_page_has_a_presence_bool() {
    use ghast_protocol::defs::p775::types::SlotComponentData;
    // Title `T`, no filtered title, author `A`, generation 0, two pages, resolved.
    let body = b"\x01T\x00\x01A\x00\x02\x08\x00\x02hi\x01\x08\x00\x02**\x08\x00\x01x\x00\x01";
    let SlotComponentData::WrittenBookContent(b) = component_in_every_26([55, 55, 57, 58], body)
    else {
        panic!("not written_book_content");
    };
    let filtered = b.pages[0].filtered_content.as_ref().unwrap();
    assert_eq!(&filtered.as_bytes()[..], b"\x08\x00\x02**");
    assert!(b.pages[1].filtered_content.is_none() && b.resolved);
}

/// `DataComponentPredicate`: each partial matcher is a bool (predicate type or component type),
/// the id and the predicate as NBT, which is kept and written back.
#[cfg(all(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#[test]
fn partial_component_matchers_carry_a_kind_and_nbt() {
    use ghast_protocol::defs::p775::types::SlotComponentData;
    use ghast_protocol::types::{ComponentPredicate, ComponentPredicateKind as Kind};
    // Any block, no properties, no NBT, no exact matcher, then the matchers: "has component 3",
    // predicate type 1 with a compound, predicate type 200 with a list, "has component 0".
    let head = b"\x01\x00\x00\x00\x00";
    let compound = b"\x0a\x01\x00\x01a\x05\x00";
    let list = b"\x09\x03\x00\x00\x00\x01\x00\x00\x00\x07";
    let body = [
        &head[..],
        b"\x04\x00\x03\x0a\x00\x01\x01",
        compound,
        b"\x01\xc8\x01",
        list,
        b"\x00\x00\x0a\x00",
    ]
    .concat();
    let SlotComponentData::CanBreak(c) = component_in_every_26([15; 4], &body) else {
        panic!("not can_break");
    };
    let m = &c.predicates[0].components.partial_matchers;
    assert_eq!(m.len(), 4);
    assert_eq!(m[0], ComponentPredicate::has_component(3));
    assert_eq!(m[1].kind, Kind::Predicate(1));
    assert_eq!(&m[1].value.as_bytes()[..], compound);
    assert_eq!(m[2].kind, Kind::Predicate(200));
    assert_eq!(&m[2].value.as_bytes()[..], list);
    assert_eq!(m[3], ComponentPredicate::has_component(0));

    // Cut short anywhere, or with a count no packet can hold: an error, for the skip too.
    let mut forged = head.to_vec();
    forged.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x07]);
    forged.extend_from_slice(&body[6..]);
    for bad in (0..body.len()).map(|n| &body[..n]).chain([&forged[..]]) {
        let bytes = Bytes::from([&[15][..], bad].concat());
        macro_rules! refused {
            ($($p:ident)*) => {$({
                use ghast_protocol::defs::$p::types::SlotComponent;
                assert!(decode_exact::<SlotComponent>(&bytes).is_err());
                assert!(SlotComponent::skip(&mut ghast_protocol::Reader::new(&bytes)).is_err());
            })*};
        }
        refused!(p775 p776 p777 p778);
    }
}

/// Network ids of `ItemUseAnimation` and `EquipmentSlot`.
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#[test]
fn use_animation_and_equipment_slot_ids() {
    use ghast_protocol::defs::p775::types::{
        SlotComponentDataConsumableAnimation as Animation, SlotComponentDataEquippableSlot as Slot,
    };
    let names: Vec<_> = (0..13).map(|i| Animation(i).name()).collect();
    assert_eq!(names[5], Some("trident"));
    assert_eq!(names[11..], [Some("spear"), None]);
    let slots = [
        "main_hand",
        "feet",
        "legs",
        "chest",
        "head",
        "off_hand",
        "body",
        "saddle",
    ];
    for (id, name) in (0..).zip(slots) {
        assert_eq!(Slot(id).name(), Some(name));
    }
}

/// `ChatTypeDecoration.Parameter` and the bits of `ServerboundSetStructureBlockPacket`.
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#[test]
fn chat_parameter_and_structure_block_ids() {
    use ghast_protocol::defs::p775::play::clientbound::ChatTypeParameterType as Parameter;
    use ghast_protocol::defs::p775::play::serverbound::UpdateStructureBlockFlags as Flags;
    let names: Vec<_> = (0..4).map(|i| Parameter(i).name()).collect();
    assert_eq!(
        names,
        [Some("sender"), Some("target"), Some("content"), None]
    );
    let flags = [
        Flags::IGNORE_ENTITIES,
        Flags::SHOW_AIR,
        Flags::SHOW_BOUNDING_BOX,
        Flags::STRICT,
    ];
    assert_eq!(flags.map(|f| f.0), [1, 2, 4, 8]);
}
