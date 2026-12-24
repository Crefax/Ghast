//! `Client::record` on every version: a short session through the engine is written in the
//! oracle's replay format (`oracle/run.sh replay --in <file>` runs it in vanilla).
//!
//! `GHAST_KEEP_RECORDINGS=<dir>` keeps the files (`<dir>/<version>.jsonl`) for an oracle replay.

use super::tests::{Script, join, opts};
use super::*;
use crate::sim::SimOptions;
use ghast_protocol::RawPacket;

fn sim_with(v: GameVersion, o: &SimOptions) -> Box<dyn Sim> {
    match v.instance() {
        GameVersion::V1_8_9 => Box::new(crate::sim::Sim18::with(o)),
        GameVersion::V1_12_2 => Box::new(crate::sim::Sim12::with(o)),
        GameVersion::V26_1 => Box::new(crate::sim::Sim26::test_overworld_with(o)),
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => Box::new(crate::sim::Sim262::test_overworld_with(o)),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => Box::new(crate::sim::Sim263::test_overworld_with(o)),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => Box::new(crate::sim::Sim264::test_overworld_with(o)),
        _ => Box::new(crate::sim::Sim16::with(o)),
    }
}

/// The row name the recording carries (the oracle harness it replays on).
fn row(v: GameVersion) -> &'static str {
    match v.instance() {
        GameVersion::V1_8_9 => "1.8.9",
        GameVersion::V1_12_2 => "1.12.2",
        GameVersion::V1_16_5 => "1.16.5",
        GameVersion::V26_2 => "26.2",
        GameVersion::V26_3 => "26.3",
        GameVersion::V26_4 => "26.4",
        _ => "26.1",
    }
}

#[test]
fn every_version_records_a_session() {
    let keep = std::env::var_os("GHAST_KEEP_RECORDINGS").map(std::path::PathBuf::from);
    let tmp = std::env::temp_dir().join(format!("ghast-record-test-{}", std::process::id()));
    for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
        let path = keep
            .clone()
            .unwrap_or_else(|| tmp.clone())
            .join(format!("{v}.jsonl"));
        let sim = sim_with(
            v,
            &SimOptions {
                record: Some(path.clone()),
                ..Default::default()
            },
        );
        let mut e = Engine::new(opts(v), sim);
        join(&mut e);
        if v.instance() == GameVersion::V1_16_5 {
            // The 1.16 test chunk is all air: a stone floor at y 63.
            use ghast_protocol::v1_16_5::play::clientbound as cb;
            for x in -16..32 {
                for z in -16..32 {
                    let raw = ghast_protocol::RawPacket::from_packet(&cb::BlockChange {
                        location: ghast_protocol::BlockPos::new(x, 63, z),
                        r#type: 1,
                    })
                    .unwrap();
                    e.sim.world_packet(&raw).unwrap();
                }
            }
        }
        let t0 = Instant::now();
        let mut n = 0u32;
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            n += 1;
            ctx.set_aim(90.0 + n as f32, 10.0);
            ctx.set_controls(Controls {
                forward: n > 3,
                jump: n % 9 == 5,
                sprint: n > 20,
                ..Controls::default()
            });
        });
        for i in 0..40 {
            // Inbound keeps flowing (the silent-server guard would freeze the behaviour).
            let now = t0 + Duration::from_millis(50 * i);
            e.note_inbound(now);
            // Server events the recording carries: an effect, a teleport, a velocity, the speed
            // attribute.
            match i {
                8 => e.handle(Inbound::EffectApplied(crate::common::StatusEffect {
                    entity_id: 7,
                    id: 8,
                    amplifier: 1,
                    duration: 600,
                    flags: 0,
                })),
                15 => e.handle(Inbound::Teleport(crate::common::Teleport {
                    x: 9.5,
                    y: 64.0,
                    z: 8.5,
                    yaw: 120.0,
                    pitch: 5.0,
                    flags: 0,
                    teleport_id: Some(5),
                    ..Default::default()
                })),
                22 => {
                    let mut m = [0.1, 0.3, -0.05];
                    if v.caps().configuration_state {
                        // 26.x sends the motion as an LpVec3: only its values reach the client.
                        m = ghast_protocol::types::LpVec3::from_vec3(m).to_vec3();
                    }
                    e.handle(Inbound::Velocity {
                        entity_id: 7,
                        motion: Vec3::new(m[0], m[1], m[2]),
                    });
                }
                26 if v.caps().item_model == crate::version::ItemModel::Components => {
                    e.handle(Inbound::Attributes {
                        entity_id: 7,
                        attributes: vec![crate::common::AttributeUpdate {
                            name: "movement_speed",
                            base: 0.1,
                            modifiers: vec![("minecraft:test_boost".into(), 0.5, 2)],
                        }],
                    });
                }
                26 => e.handle(Inbound::MovementSpeed {
                    entity_id: 7,
                    base: 0.1,
                    modifiers: vec![(
                        uuid::Uuid::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0),
                        0.5,
                        2,
                    )],
                }),
                _ => {}
            }
            e.tick(&mut b, now);
        }
        let _ = b;
        let pose_x = e.core.pose.pos.x;
        // The recorder writes the file when the session (here: the engine) ends.
        drop(e);

        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{v}: {e}"));
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{v}: {e}: {l}")))
            .collect();
        let head = &lines[0];
        assert_eq!(head["type"], "scenario", "{v}");
        assert_eq!(head["version"], row(v), "{v}");
        assert!(
            !head["fills"].as_array().unwrap().is_empty(),
            "{v}: no blocks"
        );
        let setup = &head["setup"];
        assert_eq!(setup["pos"][0][0].as_f64(), Some(8.5), "{v}: {setup}");
        assert_eq!(setup["pos"][1][0].as_f64(), Some(64.0), "{v}: {setup}");
        let ticks: Vec<&serde_json::Value> = lines.iter().filter(|l| l["type"] == "tick").collect();
        assert!(ticks.len() >= 30, "{v}: {} ticks", ticks.len());
        assert_eq!(head["ticks"].as_u64(), Some(ticks.len() as u64), "{v}");
        for (i, t) in ticks.iter().enumerate() {
            assert_eq!(t["t"].as_u64(), Some(i as u64 + 1), "{v}");
        }
        let last = ticks.last().unwrap();
        assert!(
            last["input"]["keys"].as_str().unwrap().contains("forward"),
            "{v}"
        );
        // The player walked: the recorded end is not the start (the replay compares the rest).
        let end_x = last["state"]["pos"][0][0].as_f64().unwrap();
        assert!((end_x - 8.5).abs() > 1.0, "{v}: x {end_x}");
        let _ = pose_x;
        if v.caps().item_model == crate::version::ItemModel::Components {
            // State ids are named for the replay's remapping.
            let states = head["states"].as_object().unwrap();
            assert!(
                states.values().any(|s| s == "minecraft:stone"),
                "{v}: {states:?}"
            );
        }
        let events: Vec<&str> = ticks
            .iter()
            .filter_map(|t| t["input"]["events"].as_array())
            .flatten()
            .filter_map(|e| e["type"].as_str())
            .collect();
        for want in ["effects", "teleport"] {
            assert!(events.contains(&want), "{v}: {events:?}");
        }
        // The teleport carries the replies the client sent (the oracle replay compares them
        // with vanilla's): the accept with its id and the pose taken.
        let reply: Vec<&str> = ticks
            .iter()
            .filter_map(|t| t["input"]["events"].as_array())
            .flatten()
            .find(|e| e["type"] == "teleport")
            .and_then(|e| e["ghast_reply"].as_array())
            .unwrap_or_else(|| panic!("{v}: no ghast_reply"))
            .iter()
            .map(|r| r.as_str().unwrap())
            .collect();
        let want: Vec<String> = match v {
            _ if v.caps().teleport_confirm_pose => vec![
                "TeleportConfirmPose { id: 5, x: 9.5, y: 64.0, z: 8.5, yaw: 120.0, pitch: 5.0 }"
                    .into(),
            ],
            _ => vec![
                "TeleportConfirm(5)".into(),
                "PositionLook { x: 9.5, y: 64.0, z: 8.5, yaw: 120.0, pitch: 5.0, on_ground: false }"
                    .into(),
            ],
        };
        assert_eq!(reply, want, "{v}");
        assert!(
            events.contains(&"velocity") || events.contains(&"motion"),
            "{v}: {events:?}"
        );
        assert!(
            events.contains(&"speed_attribute") || events.contains(&"attribute"),
            "{v}: {events:?}"
        );
        assert!(!path.with_extension("part").exists(), "{v}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// `block_change` of `pos` to the raw state `s`, or (`multi`) the same as a one-block
/// `multi_block_change`.
fn change(v: GameVersion, pos: ghast_protocol::BlockPos, s: u32, multi: bool) -> RawPacket {
    macro_rules! single {
        ($proto:ident) => {{
            use ghast_protocol::$proto::play::clientbound as cb;
            RawPacket::from_packet(&cb::BlockChange {
                location: pos,
                r#type: s as i32,
            })
        }};
    }
    macro_rules! legacy {
        ($proto:ident) => {{
            use ghast_protocol::$proto::play::clientbound as cb;
            if !multi {
                return single!($proto).unwrap();
            }
            RawPacket::from_packet(&cb::MultiBlockChange {
                chunk_x: pos.x >> 4,
                chunk_z: pos.z >> 4,
                records: vec![cb::MultiBlockChangeRecords {
                    horizontal_pos: ((pos.x & 15) << 4 | (pos.z & 15)) as u8,
                    y: pos.y as u8,
                    block_id: s as i32,
                }],
            })
        }};
    }
    macro_rules! sections {
        ($proto:ident $(, $edges:ident)?) => {{
            use ghast_protocol::$proto::play::clientbound as cb;
            if !multi {
                return single!($proto).unwrap();
            }
            let local = (pos.x & 15) << 8 | (pos.z & 15) << 4 | (pos.y & 15);
            RawPacket::from_packet(&cb::MultiBlockChange {
                chunk_coordinates: cb::MultiBlockChangeChunkCoordinates {
                    x: pos.x >> 4,
                    z: pos.z >> 4,
                    y: (pos.y >> 4) as _,
                },
                $($edges: false,)?
                records: vec![i64::from(s) << 12 | i64::from(local)],
            })
        }};
    }
    match v.instance() {
        GameVersion::V1_8_9 => legacy!(v1_8),
        GameVersion::V1_12_2 => legacy!(v1_12_2),
        GameVersion::V26_1 => sections!(v26_1),
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => sections!(v26_2),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => sections!(v26_3),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => sections!(v26_4),
        _ => sections!(v1_16_5, not_trust_edges),
    }
    .unwrap()
}

/// What a recording cannot carry about the world after its columns were first seen is noted
/// once each: changed blocks (not the ones sent again unchanged, nor far away), a column loaded
/// again, a new player.
#[test]
fn world_changes_are_noted() {
    const CHANGED: &str = "block changes after a column was first seen not representable";
    const AGAIN: &str = "a column sent again keeps the blocks first seen";
    const PLAYER: &str = "respawn or new world: the new player not representable";
    type Act = fn(GameVersion, &mut Engine<Box<dyn Sim>>);
    fn send_to(v: GameVersion, e: &mut Engine<Box<dyn Sim>>, x: i32, multi: bool, same: bool) {
        let pos = ghast_protocol::BlockPos::new(x, 63, 4);
        let now = e.sim.raw_block(x, 63, 4).unwrap_or(0);
        let s = if same { now } else { now ^ 16 };
        e.sim.world_packet(&change(v, pos, s, multi)).unwrap();
    }
    let cases: [(&str, Act, &[&str]); 7] = [
        ("nothing", |_, _| {}, &[]),
        (
            "unchanged",
            |v, e| {
                send_to(v, e, 3, false, true);
                send_to(v, e, 3, true, true);
            },
            &[],
        ),
        ("far away", |v, e| send_to(v, e, 5000, false, false), &[]),
        (
            "a block, twice",
            |v, e| {
                send_to(v, e, 3, false, false);
                send_to(v, e, 7, false, false);
            },
            &[CHANGED],
        ),
        (
            "a section",
            |v, e| send_to(v, e, 3, true, false),
            &[CHANGED],
        ),
        ("a column", |_, e| super::tests::load(e, 1, 0), &[AGAIN]),
        (
            "a respawn",
            |_, e| {
                e.handle(Inbound::Respawn {
                    dimension: "0".into(),
                    game_mode: crate::common::GameMode::Survival,
                    keep: 0,
                });
            },
            &[PLAYER],
        ),
    ];
    let tmp = std::env::temp_dir().join(format!("ghast-record-notes-{}", std::process::id()));
    for &v in GameVersion::ALL.iter().filter(|v| v.enabled()) {
        for (what, act, want) in cases {
            let path = tmp.join(format!("{v}.jsonl"));
            let sim = sim_with(
                v,
                &SimOptions {
                    record: Some(path.clone()),
                    ..Default::default()
                },
            );
            let mut e = Engine::new(opts(v), sim);
            join(&mut e);
            let t0 = Instant::now();
            for i in 0..6 {
                let now = t0 + Duration::from_millis(50 * i);
                e.note_inbound(now);
                if i == 3 {
                    act(v, &mut e);
                }
                e.tick(&mut Idle, now);
            }
            drop(e);
            let text = std::fs::read_to_string(&path).unwrap();
            let notes: Vec<String> = text
                .lines()
                .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
                .filter(|l| l["type"] == "ghast_note")
                .map(|l| l["note"].as_str().unwrap().to_owned())
                // 1.12.2 / 1.16.5: the hands known before the first step.
                .filter(|n| !n.contains("from before the first movement step"))
                .collect();
            assert_eq!(notes, want, "{v}: {what}");
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
