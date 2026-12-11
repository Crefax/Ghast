//! The server's look-at turn (`face_player`, `tp … facing`) on every version that has it
//! (1.16.5 and 26.x), decoded by the version's wire layer: the anchors of
//! `ClientPacketListener.handleLookAt` (an entity the client knows, else the packet's point),
//! no answer of its own, and the next movement packet carrying the new angles.

use super::tests::{engine, join};
use super::*;
use crate::common::MovePacket;
use crate::version::ClientVersion;
use bytes::BufMut;
use ghast_protocol::RawPacket;
use ghast_protocol::codec::McWrite;

/// Every version with the packet.
fn versions() -> Vec<GameVersion> {
    #[allow(unused_mut)]
    let mut v = vec![GameVersion::V1_16_5, GameVersion::V26_1];
    #[cfg(feature = "v26_2")]
    v.push(GameVersion::V26_2);
    #[cfg(feature = "v26_3")]
    v.push(GameVersion::V26_3);
    #[cfg(feature = "v26_4")]
    v.push(GameVersion::V26_4);
    v
}

fn face_id(v: GameVersion) -> i32 {
    if v == GameVersion::V1_16_5 {
        ghast_protocol::v1_16_5::play::clientbound::id::FACE_PLAYER
    } else {
        modern_cb_id!(v, FACE_PLAYER)
    }
}

/// The version's `face_player` body (the same layout on 1.16.5 and 26.x).
fn face(v: GameVersion, from_eyes: bool, p: [f64; 3], entity: Option<(i32, bool)>) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(i32::from(from_eyes));
    for c in p {
        b.put_f64(c);
    }
    match entity {
        Some((id, eyes)) => {
            b.put_u8(1);
            b.put_varint(id);
            b.put_varint(i32::from(eyes));
        }
        None => b.put_u8(0),
    }
    RawPacket::new(face_id(v), b.freeze())
}

/// Decodes with the version's wire layer, after checking the play filter lets the id through.
fn decode(v: GameVersion, raw: &RawPacket) -> Inbound {
    macro_rules! run {
        ($m:ident) => {{
            let f = crate::version::$m::play_filter(Interests::default());
            assert!(f.contains(raw.id), "{v:?}: face_player filtered out");
            crate::version::$m::decode_play(raw, &mut Default::default())
        }};
    }
    let p = match v {
        GameVersion::V1_16_5 => run!(V1_16_5),
        GameVersion::V26_1 => run!(V26_1),
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => run!(V26_2),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => run!(V26_3),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => run!(V26_4),
        _ => unreachable!("{v:?}"),
    };
    p.unwrap().expect("face_player decoded")
}

/// The looks among the tick's packets.
fn looks(out: &mut Vec<Outbound>) -> Vec<(f32, f32)> {
    let v = out
        .iter()
        .filter_map(|o| match o {
            Outbound::Move(
                MovePacket::Look { yaw, pitch, .. } | MovePacket::PositionLook { yaw, pitch, .. },
            ) => Some((*yaw, *pitch)),
            _ => None,
        })
        .collect();
    out.clear();
    v
}

fn ready(v: GameVersion, entities: bool) -> (Engine<Box<dyn Sim>>, Instant) {
    let mut e = engine(v);
    if entities {
        let cfg = crate::client::entity_config(Interests::ENTITY_TRACKING, v.caps()).unwrap();
        e.sim.set_entities(Some(cfg));
    }
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    for _ in 0..3 {
        e.tick(&mut Idle, t0);
    }
    e.outbound().clear();
    (e, t0)
}

/// The standing eye height (a `float` in the game).
const EYE: f64 = 1.62_f32 as f64;

/// A point target from the eyes and from the feet: the pose turns at once with the game's
/// `lookAt` angles, nothing is sent until the next movement packet, which carries them.
#[test]
fn face_a_point() {
    for v in versions() {
        let float = v.caps().look_at_float_horizontal;
        assert_eq!(float, v == GameVersion::V1_16_5);
        let (mut e, t0) = ready(v, false);
        for (eyes, offset) in [
            (true, [-10.0, EYE - 10.0, 3.0]),
            (false, [2.25, 7.0, -30.5]),
        ] {
            let me = e.core.pose.pos;
            let target = [me.x + offset[0], me.y + offset[1], me.z + offset[2]];
            e.handle(decode(v, &face(v, eyes, target, None)));
            let from_y = me.y + if eyes { EYE } else { 0.0 };
            let want = ghast_physics::rotation::look_at(
                target[0] - me.x,
                target[1] - from_y,
                target[2] - me.z,
                float,
            );
            assert_eq!(
                (e.core.pose.yaw, e.core.pose.pitch),
                want,
                "{v:?} eyes={eyes}"
            );
            assert!(e.outbound().is_empty(), "{v:?}: no answer of its own");
            e.tick(&mut Idle, t0);
            assert_eq!(looks(e.outbound()), [want], "{v:?} eyes={eyes}");
        }
        // Sanity of the first turn: west and down by 45 degrees, a little south.
        let (yaw, pitch) = ghast_physics::rotation::look_at(-10.0, -10.0, 3.0, float);
        assert!(
            (yaw - 73.3).abs() < 0.1 && (pitch - 43.77).abs() < 0.01,
            "{yaw} {pitch}"
        );
    }
}

/// An entity target: its (drawn) position, plus its eye height with the eyes anchor; an entity
/// the client does not know falls back to the packet's point.
#[test]
fn face_an_entity() {
    for v in versions() {
        let float = v.caps().look_at_float_horizontal;
        let (mut e, t0) = ready(v, true);
        e.sim
            .world_packet(&zombie(v, 50, [12.5, 64.0, 20.5]))
            .unwrap();
        e.tick(&mut Idle, t0);
        e.outbound().clear();
        for anchor_eyes in [true, false] {
            let me = e.core.pose.pos;
            let (zpos, zeye) = {
                let z = e.sim.entities().unwrap().get(50).expect("zombie tracked");
                (
                    z.drawn_position(),
                    f64::from(z.dimensions().unwrap().eye_height),
                )
            };
            assert!(zeye > 1.0, "{v:?} zombie eye height {zeye}");
            let lift = if anchor_eyes { zeye } else { 0.0 };
            // The packet's own point is far off: the known entity wins.
            e.handle(decode(
                v,
                &face(v, true, [0.0, 0.0, 0.0], Some((50, anchor_eyes))),
            ));
            let want = ghast_physics::rotation::look_at(
                zpos[0] - me.x,
                zpos[1] + lift - (me.y + EYE),
                zpos[2] - me.z,
                float,
            );
            assert_eq!((e.core.pose.yaw, e.core.pose.pitch), want, "{v:?}");
            e.tick(&mut Idle, t0);
            assert_eq!(looks(e.outbound()), [want], "{v:?}");
        }
        // Unknown entity: the packet's point.
        let me = e.core.pose.pos;
        let p = [me.x + 5.0, me.y + EYE, me.z];
        e.handle(decode(v, &face(v, true, p, Some((99, true)))));
        let want = ghast_physics::rotation::look_at(5.0, 0.0, 0.0, float);
        assert_eq!((e.core.pose.yaw, e.core.pose.pitch), want, "{v:?}");
        assert_eq!(want.0, -90.0);
    }
}

/// A zombie spawn at `p` (1.16.5 / 26.x layouts).
fn zombie(v: GameVersion, id: i32, p: [f64; 3]) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(id);
    b.put_u128(0x7465_7374 + id as u128);
    if v == GameVersion::V1_16_5 {
        b.put_varint(102);
        for c in p {
            b.put_f64(c);
        }
        b.put_slice(&[0; 9]);
        RawPacket::new(
            ghast_protocol::v1_16_5::play::clientbound::id::SPAWN_ENTITY_LIVING,
            b.freeze(),
        )
    } else {
        b.put_varint(i32::from(modern_entity_type!(v, "zombie")));
        for c in p {
            b.put_f64(c);
        }
        // Zero velocity (LpVec3), pitch, yaw, head yaw, data.
        b.put_slice(&[0, 0, 0, 0]);
        b.put_varint(0);
        RawPacket::new(modern_cb_id!(v, SPAWN_ENTITY), b.freeze())
    }
}
