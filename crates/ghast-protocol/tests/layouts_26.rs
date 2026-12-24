//! Layouts of 26.1 - 26.4 that the local patch layer corrects (`PATCHES` in
//! `codegen/protocol/src/main.rs`): bytes written by hand from the vanilla codecs, decoded and
//! encoded again byte for byte in every version, cut short at every length, and with a forged
//! list count.
#![cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]

use bytes::{Bytes, BytesMut};
use ghast_protocol::codec::decode_exact;
use ghast_protocol::{Decode, Encode};

/// Runs the block once per enabled version, with `$v` as the version's module.
macro_rules! each_version {
    ($v:ident => $body:block) => {
        #[cfg(feature = "v26_1")]
        {
            use ghast_protocol::v26_1 as $v;
            $body
        }
        #[cfg(feature = "v26_2")]
        {
            use ghast_protocol::v26_2 as $v;
            $body
        }
        #[cfg(feature = "v26_3")]
        {
            use ghast_protocol::v26_3 as $v;
            $body
        }
        #[cfg(feature = "v26_4")]
        {
            use ghast_protocol::v26_4 as $v;
            $body
        }
    };
}

/// Decodes `wire`, checks that it is written back unchanged and that no shorter input decodes.
fn exact<T: Decode + Encode + std::fmt::Debug>(wire: &[u8]) -> T {
    let v = decode_exact::<T>(&Bytes::copy_from_slice(wire)).unwrap();
    let mut w = BytesMut::new();
    v.encode(&mut w).unwrap();
    assert_eq!(&w[..], wire);
    for n in 0..wire.len() {
        assert!(
            decode_exact::<T>(&Bytes::copy_from_slice(&wire[..n])).is_err(),
            "{n} of {} bytes decode",
            wire.len()
        );
    }
    v
}

/// The VarInt of `i32::MAX`: a list count no packet can hold.
const FORGED_COUNT: [u8; 5] = [0xff, 0xff, 0xff, 0xff, 0x07];

/// `NewMinecartBehavior.MinecartStep`: two vectors of doubles, two rotation bytes, one float.
#[test]
fn move_minecart_steps_are_exact() {
    let steps = [
        (
            [100_000.3_f64, -60.0625, -0.1],
            [0.4, 0.0, -1e-9],
            64,
            -32,
            1.0_f32,
        ),
        ([1.5, 2.5, 3.5], [0.0, -0.04, 0.0], -128, 127, 0.25),
    ];
    let mut wire = vec![0xac, 0x02, 2];
    for (position, movement, yaw, pitch, weight) in &steps {
        for d in position.iter().chain(movement) {
            wire.extend_from_slice(&d.to_be_bytes());
        }
        wire.extend_from_slice(&[*yaw as u8, *pitch as u8]);
        wire.extend_from_slice(&weight.to_be_bytes());
    }
    assert_eq!(wire.len(), 3 + 2 * 54);
    each_version!(v => {
        use v::play::clientbound::MoveMinecart;
        let p: MoveMinecart = exact(&wire);
        assert_eq!(p.entity_id, 300);
        assert_eq!(p.steps.len(), 2);
        for (s, (position, movement, yaw, pitch, weight)) in p.steps.iter().zip(&steps) {
            assert_eq!([s.position.x, s.position.y, s.position.z], *position);
            assert_eq!([s.velocity.x, s.velocity.y, s.velocity.z], *movement);
            assert_eq!((s.yaw, s.pitch, s.weight), (*yaw, *pitch, *weight));
        }
        assert!(exact::<MoveMinecart>(&[1, 0]).steps.is_empty());
        let forged = [&[1][..], &FORGED_COUNT, &wire[3..]].concat();
        assert!(decode_exact::<MoveMinecart>(&Bytes::from(forged)).is_err());
    });
}

/// `ChatTypeDecoration.Parameter` in an inline chat type: 0 sender, 1 target, 2 content.
#[test]
fn inline_chat_type_parameters_follow_vanilla_ids() {
    // `hi`, holder 0 = inline: the chat decoration (`%s`, sender + content), the narration
    // decoration (`n`, all three), both with an empty style; name `A`, no target.
    let mut wire = b"\x08\x00\x02hi\x00".to_vec();
    wire.extend_from_slice(b"\x02%s\x02\x00\x02\x0a\x00");
    wire.extend_from_slice(b"\x01n\x03\x01\x00\x02\x0a\x00");
    wire.extend_from_slice(b"\x08\x00\x01A\x00");
    each_version!(v => {
        use ghast_protocol::types::Holder;
        use v::play::clientbound::{ChatTypeParameterType as P, ProfilelessChat};
        let p: ProfilelessChat = exact(&wire);
        let Holder::Inline(t) = &p.r#type else {
            panic!("not an inline chat type");
        };
        assert_eq!(t.chat.parameters, [P::SENDER, P::CONTENT]);
        assert_eq!(t.narration.parameters, [P::TARGET, P::SENDER, P::CONTENT]);
        assert_eq!(P(1).name(), Some("target"));
    });
}

/// `ServerboundSetStructureBlockPacket`: the seed is a VarLong, the flags are bits.
#[test]
fn update_structure_block_seed_and_flags() {
    let head = [
        &[0, 0, 0, 0x40, 0, 0, 0x20, 0x03][..], // x 1, y 3, z 2
        &[1, 2],                                // save, mode corner
        b"\x03a:b",
        &[0xff, 0, 1, 5, 6, 7], // offset and size
        &[1, 3],                // mirror, rotation
        b"\x01m",
        &1.0_f32.to_be_bytes(),
    ]
    .concat();
    let seeds: [(i64, &[u8]); 4] = [
        (5, &[5]),
        (
            -2,
            &[0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01],
        ),
        (1 << 35, &[0x80, 0x80, 0x80, 0x80, 0x80, 0x01]),
        (
            i64::MAX,
            &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f],
        ),
    ];
    each_version!(v => {
        use v::play::serverbound::{UpdateStructureBlock, UpdateStructureBlockFlags as F};
        for (seed, bytes) in seeds {
            for (flags, bit) in [
                (F::IGNORE_ENTITIES, 1),
                (F::SHOW_AIR, 2),
                (F::SHOW_BOUNDING_BOX, 4),
                (F::STRICT, 8),
                (F(F::SHOW_AIR.0 | F::STRICT.0), 10),
            ] {
                let p: UpdateStructureBlock = exact(&[&head[..], bytes, &[bit]].concat());
                assert_eq!((p.seed, p.flags), (seed, flags));
                assert_eq!((p.location.x, p.location.y, p.location.z), (1, 3, 2));
                assert_eq!((p.offset_x, p.size_z, p.rotation), (-1, 7, 3));
            }
        }
    });
}

/// `DebugGoalInfo`: a counted list of goals, in an event as in an update.
#[test]
fn debug_goal_selectors_are_a_list() {
    // Subscription 4, two goals: priority, running, name.
    let wire = b"\x04\x02\x01\x01\x04swim\x80\x01\x00\x01b";
    each_version!(v => {
        use v::play::clientbound::DebugEvent;
        use v::types::DebugSubscriptionEventValue as Value;
        let p: DebugEvent = exact(wire);
        let Value::GoalSelectors(g) = &p.event.value else {
            panic!("not goal selectors");
        };
        let goals: Vec<_> = g.goals.iter().map(|g| (g.priority, g.running, &*g.name)).collect();
        assert_eq!(goals, [(1, true, "swim"), (128, false, "b")]);
        let forged = [&[4][..], &FORGED_COUNT, &wire[2..]].concat();
        assert!(decode_exact::<DebugEvent>(&Bytes::from(forged)).is_err());
    });
}

/// Values whose names minecraft-data has differently: the names of vanilla's registries and
/// enums, on the ids they always had.
#[test]
fn names_follow_vanilla() {
    each_version!(v => {
        use v::play::clientbound::{BlockBreakAnimation, SlotDisplay, SlotDisplayData, SlotDisplayType};
        use v::types::NodeType;
        assert_eq!(SlotDisplayType::DYED, SlotDisplayType(7));
        // `dyed` with two empty displays.
        let d: SlotDisplay = exact(&[7, 0, 0]);
        assert!(matches!(d.data, SlotDisplayData::Dyed(_)));
        for (ty, id, name) in [
            (NodeType::ON_TOP_OF_POWDER_SNOW, 6, "on_top_of_powder_snow"),
            (NodeType::FIRE_IN_NEIGHBOR, 13, "fire_in_neighbor"),
            (NodeType::FIRE, 14, "fire"),
            (NodeType::DAMAGING_IN_NEIGHBOR, 15, "damaging_in_neighbor"),
            (NodeType::DAMAGING, 16, "damaging"),
            (NodeType::BIG_MOBS_CLOSE_TO_DANGER, 26, "big_mobs_close_to_danger"),
        ] {
            assert_eq!((ty.0, ty.name()), (id, Some(name)));
        }
        // Entity 1, the block at 0 0 0, progress 255 ("no crack").
        let b: BlockBreakAnimation = exact(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 255]);
        assert_eq!(b.destroy_stage, 255_u8);
    });
}
