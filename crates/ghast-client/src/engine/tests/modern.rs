//! The engine replays of a modern version's oracle goldens (`tests/golden/<version>/`): joins,
//! teleports, elytra, riptide, entities, the border, the nether, boats, minecarts, item use and the
//! entity pick, through the whole engine. Mounted once per modern version by `v26_*.rs` with
//! that version's modules (`proto`, `inv`, `data`, `golden`), `ModernSim`, `Marker`, `Wire`,
//! `GAME`, `INVENTORY` and `GOLDEN` as `super::*`.

#![allow(clippy::too_many_lines)]

use super::*;

/// As in the oracle's teleport goldens (`tests/golden/<version>/teleports.jsonl.gz`):
/// the tick a position packet arrives sends teleport_confirm, then position_look at the
/// pose `apply_teleport` gives, then the tick's own movement packet and tick_end.
#[test]
fn teleport_reply_matches_the_golden_order() {
    let mut e = engine(GAME);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut b = Idle;
    for _ in 0..3 {
        e.tick(&mut b, t0);
    }
    e.outbound().clear();
    let tp = Teleport {
        x: 2.0,
        y: 0.0,
        z: -1.0,
        yaw: 120.0,
        pitch: -20.0,
        // Relative x, y, z and yaw (0x1 | 0x2 | 0x4 | 0x8); delta absolute.
        flags: 0x0f,
        relative: 0x0f,
        teleport_id: Some(9),
        delta: Vec3::new(0.3, 0.42, -0.25),
    };
    let before = e.core.pose;
    e.handle(Inbound::Teleport(tp));
    e.tick(&mut b, t0);
    let out = std::mem::take(e.outbound());
    let want = Vec3::new(before.pos.x + 2.0, before.pos.y, before.pos.z - 1.0);
    if GAME.caps().teleport_confirm_pose {
        // 26.3: one accept_teleportation with the pose, no position_look after it.
        assert_eq!(
            out[0],
            Outbound::TeleportConfirmPose {
                id: 9,
                pos: want,
                yaw: before.yaw + 120.0,
                pitch: -20.0,
            }
        );
        assert!(matches!(out[1], Outbound::Move(_)), "{out:?}");
        assert_eq!(out[2..], [Outbound::TickEnd]);
        return;
    }
    assert_eq!(out[0], Outbound::TeleportConfirm(9));
    match out[1] {
        Outbound::Move(MovePacket::PositionLook {
            pos,
            yaw,
            pitch,
            on_ground,
            ..
        }) => {
            assert_eq!(
                pos,
                Vec3::new(before.pos.x + 2.0, before.pos.y, before.pos.z - 1.0)
            );
            assert_eq!((yaw, pitch, on_ground), (before.yaw + 120.0, -20.0, false));
        }
        ref o => panic!("unexpected {o:?}"),
    }
    assert!(matches!(out[2], Outbound::Move(_)), "{out:?}");
    assert_eq!(out[3..], [Outbound::TickEnd]);
}

/// The oracle's elytra cases (`tests/golden/<version>/elytra.jsonl.gz`) through the whole engine:
/// the inbound events as the packets a server sends (own shared flags and firework rockets as
/// `set_entity_data` / `add_entity` / `remove_entities`, the chest slot as a window 0 slot),
/// the keys from the behaviour, the oracle's mouse; every movement, `entity_action` and
/// `player_input` packet must equal the real client's.
#[test]
fn elytra_matches_the_oracle() {
    use golden::{ext_of, player_of};
    use proto::play::clientbound as cb;
    use proto::types::{
        EntityMetadataEntry, EntityMetadataEntryType as T, EntityMetadataEntryValue as V,
    };
    use serde_json::Value;
    use std::io::BufRead;
    let path = format!(
        "{}/../../tests/golden/{GOLDEN}/elytra.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(path).unwrap();
    let lines: Vec<Value> = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    let f64v = |v: &Value| f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    let f32v = |v: &Value| f32::from_bits(u32::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    // Packet body as the generated encoder writes it.
    fn body<P: ghast_protocol::Packet + ghast_protocol::Encode>(p: &P) -> bytes::Bytes {
        let mut enc = ghast_protocol::FrameEncoder::new();
        enc.write_packet(p).unwrap();
        let out = enc.out_mut().split().freeze();
        let mut r = &out[..];
        let skip_varint = |r: &mut &[u8]| {
            while r[0] & 0x80 != 0 {
                *r = &r[1..];
            }
            *r = &r[1..];
        };
        skip_varint(&mut r); // length
        skip_varint(&mut r); // id
        bytes::Bytes::copy_from_slice(r)
    }
    let metadata = |id: i32, key: u8, ty: T, value: V| RawPacket {
        id: cb::id::ENTITY_METADATA,
        body: body(&cb::EntityMetadata {
            entity_id: id,
            metadata: vec![EntityMetadataEntry {
                key,
                r#type: ty,
                value,
            }],
        }),
    };
    let key_name = |o: &Outbound| -> Option<Value> {
        Some(match *o {
            Outbound::Move(MovePacket::Position {
                pos,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "position",
                    [pos.x.to_bits(), pos.y.to_bits(), pos.z.to_bits()],
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::PositionLook {
                pos,
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "position_look",
                    [pos.x.to_bits(), pos.y.to_bits(), pos.z.to_bits()],
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Look {
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "look",
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Flying {
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!(["flying", on_ground, horizontal_collision])
            }
            Outbound::EntityAction { action, .. } => serde_json::json!([
                "entity_action",
                match action {
                    EntityAction::StartSprinting => "start_sprinting",
                    EntityAction::StopSprinting => "stop_sprinting",
                    EntityAction::StartFallFlying => "start_fall_flying",
                    _ => "other",
                }
            ]),
            Outbound::UseItem { off_hand, .. } => {
                serde_json::json!(["use_item", i32::from(off_hand)])
            }
            Outbound::Swing => serde_json::json!(["arm_animation", 0]),
            Outbound::SwingOffHand => serde_json::json!(["arm_animation", 1]),
            Outbound::PlayerInput(c) => serde_json::json!([
                "player_input",
                [
                    c.forward, c.back, c.left, c.right, c.jump, c.sneak, c.sprint
                ]
            ]),
            _ => return None,
        })
    };
    let golden = |p: &Value| -> Option<Value> {
        let v3 = |v: &Value| {
            [
                f64v(&v[0]).to_bits(),
                f64v(&v[1]).to_bits(),
                f64v(&v[2]).to_bits(),
            ]
        };
        let (og, hc) = (&p["on_ground"], &p["horizontal_collision"]);
        Some(match p["name"].as_str().unwrap() {
            "position" => serde_json::json!(["position", v3(&p["pos"]), og, hc]),
            "position_look" => serde_json::json!([
                "position_look",
                v3(&p["pos"]),
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "look" => serde_json::json!([
                "look",
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "flying" => serde_json::json!(["flying", og, hc]),
            "entity_action" => serde_json::json!(["entity_action", p["action_name"]]),
            "use_item" => serde_json::json!(["use_item", p["hand"]]),
            "arm_animation" => serde_json::json!(["arm_animation", p["hand"]]),
            "player_input" => {
                let i = &p["input"];
                serde_json::json!([
                    "player_input",
                    [
                        i["forward"],
                        i["backward"],
                        i["left"],
                        i["right"],
                        i["jump"],
                        i["shift"],
                        i["sprint"]
                    ]
                ])
            }
            _ => return None,
        })
    };
    /// Holds the golden keys for the tick.
    struct Keys(Controls, bool);
    impl Behavior for Keys {
        fn name(&self) -> &str {
            "elytra-replay"
        }
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            ctx.set_controls(self.0);
            ctx.set_buttons(crate::Buttons {
                left: false,
                right: self.1,
            });
        }
    }
    let elytra = inv::item_id("elytra").unwrap();
    // Hand-written cases with the events and setup this replay drives.
    let wanted = [
        "elytra_start_glide",
        "elytra_jump_from_ground",
        "elytra_no_chest",
        "elytra_landing",
        "elytra_steep",
        "elytra_fireworks",
        "elytra_firework_not_gliding",
        "elytra_server_flags",
        "elytra_setup_gliding",
        "elytra_unequip",
        "elytra_rocket_chunk_edge",
        "elytra_rocket_chunk_edge_left",
        "elytra_firework_use",
    ];
    let (mut cases, mut ticks_done, mut packets, mut uses) = (0, 0, 0, 0);
    let mut i = 0;
    while i < lines.len() {
        let sc = &lines[i];
        let name = sc["name"].as_str().unwrap().to_owned();
        let mut ticks = Vec::new();
        i += 1;
        while i < lines.len() && lines[i]["type"] == "tick" {
            ticks.push(&lines[i]);
            i += 1;
        }
        if !wanted.contains(&name.as_str()) {
            continue;
        }
        cases += 1;
        let setup = &sc["setup"];
        let mut o = opts(GAME);
        o.inventory = INVENTORY;
        let ext = setup.get("ext");
        if ext
            .and_then(|x| x.get("left_handed"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            o.settings.main_hand = 0;
        }
        let mut e: Engine<Box<dyn Sim>> = Engine::new(o, Box::new(ModernSim::test_overworld()));
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 7,
            game_mode: GameMode::Survival,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        // Our entity id for the own-entity packets (the login packet's).
        e.sim.test_set_own_id(7);
        for r in sc["loaded_chunks"].as_array().unwrap() {
            let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
            for x in r[0]..=r[2] {
                for z in r[1]..=r[3] {
                    load(&mut e, x, z);
                }
            }
        }
        for fill in sc["fills"].as_array().unwrap() {
            assert_eq!(
                sc["states"][fill[6].as_i64().unwrap().to_string()],
                "minecraft:stone",
                "{name}"
            );
            assert_eq!(
                (fill[1].as_i64(), fill[4].as_i64()),
                (Some(63), Some(63)),
                "{name}"
            );
        }
        if let Some(h) = ext.and_then(|x| x.get("hand")).and_then(Value::as_str) {
            let id = inv::item_id(h).unwrap();
            e.inventory_mut()
                .on_set_slot(0, 36, Some(ghast_inventory::Stack::new(id, 16, 0)));
        }
        if ext.and_then(|x| x.get("chest")).and_then(Value::as_str) == Some("elytra") {
            assert!(ext.unwrap().get("chest_damage").is_none(), "{name}");
            e.inventory_mut()
                .on_set_slot(0, 6, Some(ghast_inventory::Stack::new(elytra, 1, 0)));
        }
        e.handle(Inbound::Teleport(Teleport {
            x: f64v(&setup["pos"][0]),
            y: f64v(&setup["pos"][1]),
            z: f64v(&setup["pos"][2]),
            yaw: f32v(&setup["yaw"]),
            pitch: f32v(&setup["pitch"]),
            teleport_id: None,
            ..Default::default()
        }));
        let p = player_of(sc, ticks[0]);
        e.sim.test_set_modern(p, ext_of(sc, ticks[0]));
        e.core.pose.pos = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
        e.core.pose.yaw = p.yaw;
        e.core.pose.pitch = p.pitch;
        e.core.level.started = true;
        e.core.test_set_loaded();
        e.core.ready = true;
        e.outbound().clear();
        let t0 = Instant::now();
        for (k, rec) in ticks.iter().enumerate().skip(1) {
            let input = &rec["input"];
            for ev in input["events"].as_array().into_iter().flatten() {
                match ev["type"].as_str().unwrap() {
                    "shared_flags" => {
                        let cur = e.sim.test_shared_flags();
                        let set = ev["set"].as_u64().unwrap() as u8;
                        let clear = ev["clear"].as_u64().unwrap() as u8;
                        let next = (cur & !clear) | set;
                        e.sim
                            .world_packet(&metadata(7, 0, T::BYTE, V::Byte(next as i8)))
                            .unwrap();
                    }
                    "firework" => {
                        let id = ev["id"].as_i64().unwrap() as i32;
                        let pos = e.core.pose.pos;
                        let spawn = RawPacket {
                            id: cb::id::SPAWN_ENTITY,
                            body: body(&cb::SpawnEntity {
                                entity_id: id,
                                object_uuid: uuid::Uuid::from_u64_pair(0x6669_7265, id as u64),
                                r#type: i32::from(
                                    data::entity_by_name("firework_rocket").unwrap().id,
                                ),
                                x: pos.x,
                                y: pos.y,
                                z: pos.z,
                                velocity: ghast_protocol::types::LpVec3::ZERO,
                                pitch: 0,
                                yaw: 0,
                                head_pitch: 0,
                                object_data: 0,
                            }),
                        };
                        e.sim.world_packet(&spawn).unwrap();
                        e.sim
                            .world_packet(&metadata(
                                id,
                                9,
                                T::OPTIONAL_UNSIGNED_INT,
                                V::OptionalUnsignedInt(8),
                            ))
                            .unwrap();
                    }
                    "remove_entity" => {
                        let raw = RawPacket {
                            id: cb::id::ENTITY_DESTROY,
                            body: body(&cb::EntityDestroy {
                                entity_ids: vec![ev["id"].as_i64().unwrap() as i32],
                            }),
                        };
                        e.sim.world_packet(&raw).unwrap();
                    }
                    "equipment" => {
                        assert_eq!(ev["slot"], "chest");
                        let item = (ev["item"] == "elytra")
                            .then(|| ghast_inventory::Stack::new(elytra, 1, 0));
                        e.inventory_mut().on_set_slot(0, 6, item);
                    }
                    other => panic!("{name}: event {other}"),
                }
            }
            let keys = input["keys"].as_str().unwrap();
            let has = |k: &str| keys.split(',').any(|n| n == k);
            let mut b = Keys(
                Controls {
                    forward: has("forward"),
                    back: has("back"),
                    left: has("left"),
                    right: has("right"),
                    jump: has("jump"),
                    sneak: has("sneak"),
                    sprint: has("sprint"),
                },
                has("use"),
            );
            e.core
                .force_look((f32v(&input["yaw"]), f32v(&input["pitch"])));
            e.note_inbound(t0);
            let sent_look = (e.core.sent.yaw, e.core.sent.pitch);
            e.tick(&mut b, t0);
            if name == "riptide_rain_minecart" {
                // A passenger's release answers false and launches nothing
                // (`TridentItem.releaseUsing`; the seat hides the launch from the packets).
                assert!(!e.sim.release_succeeded(), "{name} tick {k}: released");
            }
            let out = std::mem::take(e.outbound());
            // use_item carries the rotation of the tick's movement packet (the wire layer's
            // prepare_play), the rotation the real client sends.
            if let Some(u) = rec["packets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["name"] == "use_item")
            {
                use crate::version::ClientVersion;
                let mut wire = Wire::default();
                wire.set_last_look(sent_look.0, sent_look.1);
                Marker::prepare_play(&out, &mut wire);
                let mut enc = ghast_protocol::FrameEncoder::new();
                for o in out.iter().filter(|o| matches!(o, Outbound::UseItem { .. })) {
                    Marker::write_play(&mut enc, o, &mut wire).unwrap();
                }
                let frame = enc.out_mut().split().freeze();
                // ... then yaw and pitch (f32 big-endian) end the packet.
                let n = frame.len();
                let yaw = f32::from_be_bytes(frame[n - 8..n - 4].try_into().unwrap());
                let pitch = f32::from_be_bytes(frame[n - 4..].try_into().unwrap());
                assert_eq!(
                    (yaw.to_bits(), pitch.to_bits()),
                    (f32v(&u["yaw"]).to_bits(), f32v(&u["pitch"]).to_bits()),
                    "{name} tick {k}: use_item rotation"
                );
                uses += 1;
            }
            let got: Vec<Value> = out.iter().filter_map(&key_name).collect();
            let want: Vec<Value> = rec["packets"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(&golden)
                .collect();
            assert_eq!(got, want, "{name} tick {k}");
            packets += want.len();
            ticks_done += 1;
        }
    }
    eprintln!(
        "elytra through the engine: {cases} cases, {ticks_done} ticks, {packets} packets identical ({uses} use_item rotations)"
    );
    assert_eq!(cases, wanted.len());
    assert!(uses >= 2, "{uses}");
}

/// The oracle's riptide cases (`tests/golden/<version>/riptide.jsonl.gz`) through the whole engine:
/// the trident with its riptide enchantment in the main hand (the enchantment registry
/// synced as in configuration), the rain as weather game events, the server's living flags
/// as `set_entity_data`, the use key from the behaviour; every movement, `entity_action`,
/// `player_input`, `use_item` and `player_action` packet must equal the real client's.
#[test]
fn riptide_matches_the_oracle() {
    use golden::{ext_of, player_of};
    use proto::play::clientbound as cb;
    use proto::types::{
        EntityMetadataEntry, EntityMetadataEntryType as T, EntityMetadataEntryValue as V,
    };
    use serde_json::Value;
    use std::io::BufRead;
    let path = format!(
        "{}/../../tests/golden/{GOLDEN}/riptide.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(path).unwrap();
    let lines: Vec<Value> = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    let f64v = |v: &Value| f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    let f32v = |v: &Value| f32::from_bits(u32::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    // Packet body as the generated encoder writes it.
    fn body<P: ghast_protocol::Packet + ghast_protocol::Encode>(p: &P) -> bytes::Bytes {
        let mut enc = ghast_protocol::FrameEncoder::new();
        enc.write_packet(p).unwrap();
        let out = enc.out_mut().split().freeze();
        let mut r = &out[..];
        let skip_varint = |r: &mut &[u8]| {
            while r[0] & 0x80 != 0 {
                *r = &r[1..];
            }
            *r = &r[1..];
        };
        skip_varint(&mut r); // length
        skip_varint(&mut r); // id
        bytes::Bytes::copy_from_slice(r)
    }
    let metadata = |id: i32, key: u8, ty: T, value: V| RawPacket {
        id: cb::id::ENTITY_METADATA,
        body: body(&cb::EntityMetadata {
            entity_id: id,
            metadata: vec![EntityMetadataEntry {
                key,
                r#type: ty,
                value,
            }],
        }),
    };
    let key_name = |o: &Outbound| -> Option<Value> {
        Some(match *o {
            Outbound::Move(MovePacket::Position {
                pos,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "position",
                    [pos.x.to_bits(), pos.y.to_bits(), pos.z.to_bits()],
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::PositionLook {
                pos,
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "position_look",
                    [pos.x.to_bits(), pos.y.to_bits(), pos.z.to_bits()],
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Look {
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "look",
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Flying {
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!(["flying", on_ground, horizontal_collision])
            }
            Outbound::EntityAction { action, .. } => serde_json::json!([
                "entity_action",
                match action {
                    EntityAction::StartSprinting => "start_sprinting",
                    EntityAction::StopSprinting => "stop_sprinting",
                    EntityAction::StartFallFlying => "start_fall_flying",
                    _ => "other",
                }
            ]),
            Outbound::Dig {
                status: crate::common::DigStatus::ReleaseUseItem,
                ..
            } => serde_json::json!([
                "block_dig",
                wire_row::dig_status_id(crate::common::DigStatus::ReleaseUseItem)
            ]),
            Outbound::UseItem { off_hand, .. } => {
                serde_json::json!(["use_item", i32::from(off_hand)])
            }
            Outbound::Swing => serde_json::json!(["arm_animation", 0]),
            Outbound::SwingOffHand => serde_json::json!(["arm_animation", 1]),
            Outbound::PlayerInput(c) => serde_json::json!([
                "player_input",
                [
                    c.forward, c.back, c.left, c.right, c.jump, c.sneak, c.sprint
                ]
            ]),
            _ => return None,
        })
    };
    let golden = |p: &Value| -> Option<Value> {
        let v3 = |v: &Value| {
            [
                f64v(&v[0]).to_bits(),
                f64v(&v[1]).to_bits(),
                f64v(&v[2]).to_bits(),
            ]
        };
        let (og, hc) = (&p["on_ground"], &p["horizontal_collision"]);
        Some(match p["name"].as_str().unwrap() {
            "position" => serde_json::json!(["position", v3(&p["pos"]), og, hc]),
            "position_look" => serde_json::json!([
                "position_look",
                v3(&p["pos"]),
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "look" => serde_json::json!([
                "look",
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "flying" => serde_json::json!(["flying", og, hc]),
            "entity_action" => serde_json::json!(["entity_action", p["action_name"]]),
            "use_item" => serde_json::json!(["use_item", p["hand"]]),
            "block_dig" => serde_json::json!(["block_dig", p["status"]]),
            "arm_animation" => serde_json::json!(["arm_animation", p["hand"]]),
            "player_input" => {
                let i = &p["input"];
                serde_json::json!([
                    "player_input",
                    [
                        i["forward"],
                        i["backward"],
                        i["left"],
                        i["right"],
                        i["jump"],
                        i["shift"],
                        i["sprint"]
                    ]
                ])
            }
            _ => return None,
        })
    };
    /// Holds the golden keys for the tick.
    struct Keys(Controls, bool);
    impl Behavior for Keys {
        fn name(&self) -> &str {
            "elytra-replay"
        }
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            ctx.set_controls(self.0);
            ctx.set_buttons(crate::Buttons {
                left: false,
                right: self.1,
            });
        }
    }
    let elytra = inv::item_id("elytra").unwrap();
    // Hand-written cases with the events and setup this replay drives.
    let wanted = [
        "riptide_water",
        "riptide_short_hold",
        "riptide_dry",
        "riptide_rain",
        "riptide_rain_roof",
        "riptide_wall",
        "riptide_level1",
        "riptide_level2",
        "riptide_level3",
        "riptide_spin_pose",
        "riptide_then_glide",
        "riptide_rain_minecart",
        "riptide_hit_zombie",
        "riptide_hit_armor_stand",
        "riptide_hit_cow_late",
        "riptide_pass_minecart",
        "riptide_minecart_wall",
        "riptide_boat_then_zombie",
        "riptide_miss_zombie",
        "riptide_wall_zombie",
        "riptide_minecart_wall_zombie",
    ];
    // The spin touching other entities: with entity tracking.
    let tracked = |n: &str| wanted[12..].contains(&n);
    let (mut cases, mut ticks_done, mut packets, mut uses) = (0, 0, 0, 0);
    let mut i = 0;
    while i < lines.len() {
        let sc = &lines[i];
        let name = sc["name"].as_str().unwrap().to_owned();
        let mut ticks = Vec::new();
        i += 1;
        while i < lines.len() && lines[i]["type"] == "tick" {
            ticks.push(&lines[i]);
            i += 1;
        }
        if !wanted.contains(&name.as_str()) {
            continue;
        }
        cases += 1;
        let setup = &sc["setup"];
        let mut o = opts(GAME);
        o.inventory = INVENTORY;
        let ext = setup.get("ext");
        if ext
            .and_then(|x| x.get("left_handed"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            o.settings.main_hand = 0;
        }
        let mut e: Engine<Box<dyn Sim>> = Engine::new(o, Box::new(ModernSim::test_overworld()));
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 7,
            game_mode: GameMode::Survival,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        // Our entity id for the own-entity packets (the login packet's).
        e.sim.test_set_own_id(7);
        if tracked(&name) {
            e.sim.set_entities(Some(
                ghast_entity::Config::default()
                    .with_metadata(false)
                    .with_equipment(false)
                    .with_effects(false)
                    .with_events(false),
            ));
        }
        for r in sc["loaded_chunks"].as_array().unwrap() {
            let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
            for x in r[0]..=r[2] {
                for z in r[1]..=r[3] {
                    load(&mut e, x, z);
                }
            }
        }
        // The stone layer y 63 is the test chunks' own; the other fills as block changes.
        for fill in sc["fills"].as_array().unwrap() {
            let v: Vec<i64> = (0..7).map(|k| fill[k].as_i64().unwrap()).collect();
            let state = sc["states"][v[6].to_string()].as_str().unwrap();
            if state == "minecraft:stone" && v[1] == 63 && v[4] == 63 {
                continue;
            }
            let id = data::BlockState::parse(state.strip_prefix("minecraft:").unwrap_or(state))
                .or_else(|| data::BlockState::parse(state))
                .unwrap()
                .id();
            for x in v[0]..=v[3] {
                for y in v[1]..=v[4] {
                    for z in v[2]..=v[5] {
                        let pos = ((x & 0x3FF_FFFF) << 38) | ((z & 0x3FF_FFFF) << 12) | (y & 0xFFF);
                        let mut b = pos.to_be_bytes().to_vec();
                        let mut st = u32::from(id);
                        loop {
                            let byte = (st & 0x7f) as u8;
                            st >>= 7;
                            if st == 0 {
                                b.push(byte);
                                break;
                            }
                            b.push(byte | 0x80);
                        }
                        e.sim
                            .world_packet(&RawPacket {
                                id: cb::id::BLOCK_CHANGE,
                                body: bytes::Bytes::from(b),
                            })
                            .unwrap();
                    }
                }
            }
        }
        // The enchantment registry as configuration syncs it (names only: vanilla data).
        {
            use proto::configuration::clientbound as cc;
            let reg = cc::RegistryData {
                id: "minecraft:enchantment".into(),
                entries: ["minecraft:riptide"]
                    .iter()
                    .map(|k| cc::RegistryDataEntries {
                        key: (*k).into(),
                        value: None,
                    })
                    .collect(),
            };
            let raw = RawPacket {
                id: cc::id::REGISTRY_DATA,
                body: body(&reg),
            };
            e.sim.registry_data(&raw);
            // ... and as the inventory gets it (the riptide strength reads it).
            let mut names = inv::HashRegistries::default();
            names.add("minecraft:enchantment", ["minecraft:riptide"]);
            wire_row::inv_set_registries(e.inventory_mut(), names);
            wire_row::inv_on_registry_data(e.inventory_mut(), raw.body.clone());
        }
        if ext.and_then(|x| x.get("raining")).and_then(Value::as_bool) == Some(true) {
            e.handle(Inbound::GameState {
                reason: 1,
                value: 0.0,
            });
            e.handle(Inbound::GameState {
                reason: 7,
                value: 1.0,
            });
        }
        let mut living = 0u8;
        // The setup's entities (a vehicle to ride).
        for ev in ext
            .and_then(|x| x.get("entities"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = ev["id"].as_i64().unwrap() as i32;
            let pos = &ev["pos"];
            let raw = RawPacket {
                id: cb::id::SPAWN_ENTITY,
                body: body(&cb::SpawnEntity {
                    entity_id: id,
                    object_uuid: uuid::Uuid::from_u64_pair(0x65_6e74, id as u64),
                    r#type: i32::from(
                        data::entity_by_name(ev["entity"].as_str().unwrap())
                            .unwrap()
                            .id,
                    ),
                    x: f64v(&pos[0]),
                    y: f64v(&pos[1]),
                    z: f64v(&pos[2]),
                    velocity: ghast_protocol::types::LpVec3::ZERO,
                    pitch: 0,
                    yaw: (f32v(&ev["yaw"]) * 256.0 / 360.0).floor() as i32 as i8,
                    head_pitch: 0,
                    object_data: 0,
                }),
            };
            e.sim.world_packet(&raw).unwrap();
        }
        if let Some(h) = ext.and_then(|x| x.get("hand")).and_then(Value::as_str) {
            let id = inv::item_id(h).unwrap();
            let mut stack = ghast_inventory::Stack::new(id, 1, 0);
            if let Some(level) = ext.and_then(|x| x.get("riptide")).and_then(Value::as_u64) {
                // enchantments: one entry, registry index 0 (riptide), the level.
                let patch = enchantments_patch(&[1, 0, level as u8]);
                stack = stack.with_data(ghast_inventory::ItemData::Components(Box::new(patch)));
            }
            e.inventory_mut().on_set_slot(0, 36, Some(stack));
        }
        if ext.and_then(|x| x.get("chest")).and_then(Value::as_str) == Some("elytra") {
            assert!(ext.unwrap().get("chest_damage").is_none(), "{name}");
            e.inventory_mut()
                .on_set_slot(0, 6, Some(ghast_inventory::Stack::new(elytra, 1, 0)));
        }
        e.handle(Inbound::Teleport(Teleport {
            x: f64v(&setup["pos"][0]),
            y: f64v(&setup["pos"][1]),
            z: f64v(&setup["pos"][2]),
            yaw: f32v(&setup["yaw"]),
            pitch: f32v(&setup["pitch"]),
            teleport_id: None,
            ..Default::default()
        }));
        let p = player_of(sc, ticks[0]);
        e.sim.test_set_modern(p, ext_of(sc, ticks[0]));
        e.core.pose.pos = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
        e.core.pose.yaw = p.yaw;
        e.core.pose.pitch = p.pitch;
        e.core.level.started = true;
        e.core.test_set_loaded();
        e.core.ready = true;
        e.outbound().clear();
        let t0 = Instant::now();
        for (k, rec) in ticks.iter().enumerate().skip(1) {
            let input = &rec["input"];
            for ev in input["events"].as_array().into_iter().flatten() {
                match ev["type"].as_str().unwrap() {
                    "shared_flags" => {
                        let cur = e.sim.test_shared_flags();
                        let set = ev["set"].as_u64().unwrap() as u8;
                        let clear = ev["clear"].as_u64().unwrap() as u8;
                        let next = (cur & !clear) | set;
                        e.sim
                            .world_packet(&metadata(7, 0, T::BYTE, V::Byte(next as i8)))
                            .unwrap();
                    }
                    "firework" => {
                        let id = ev["id"].as_i64().unwrap() as i32;
                        let pos = e.core.pose.pos;
                        let spawn = RawPacket {
                            id: cb::id::SPAWN_ENTITY,
                            body: body(&cb::SpawnEntity {
                                entity_id: id,
                                object_uuid: uuid::Uuid::from_u64_pair(0x6669_7265, id as u64),
                                r#type: i32::from(
                                    data::entity_by_name("firework_rocket").unwrap().id,
                                ),
                                x: pos.x,
                                y: pos.y,
                                z: pos.z,
                                velocity: ghast_protocol::types::LpVec3::ZERO,
                                pitch: 0,
                                yaw: 0,
                                head_pitch: 0,
                                object_data: 0,
                            }),
                        };
                        e.sim.world_packet(&spawn).unwrap();
                        e.sim
                            .world_packet(&metadata(
                                id,
                                9,
                                T::OPTIONAL_UNSIGNED_INT,
                                V::OptionalUnsignedInt(8),
                            ))
                            .unwrap();
                    }
                    "remove_entity" => {
                        let raw = RawPacket {
                            id: cb::id::ENTITY_DESTROY,
                            body: body(&cb::EntityDestroy {
                                entity_ids: vec![ev["id"].as_i64().unwrap() as i32],
                            }),
                        };
                        e.sim.world_packet(&raw).unwrap();
                    }
                    "ride" => {
                        // The oracle's player is entity 1, ours 7.
                        let passengers = ev["passengers"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| match v.as_i64().unwrap() as i32 {
                                1 => 7,
                                x => x,
                            })
                            .collect();
                        let raw = RawPacket {
                            id: cb::id::SET_PASSENGERS,
                            body: body(&cb::SetPassengers {
                                entity_id: ev["vehicle"].as_i64().unwrap() as i32,
                                passengers,
                            }),
                        };
                        e.sim.world_packet(&raw).unwrap();
                    }
                    "living_flags" => {
                        let set = ev["set"].as_u64().unwrap() as u8;
                        let clear = ev["clear"].as_u64().unwrap() as u8;
                        living = (living & !clear) | set;
                        e.sim
                            .world_packet(&metadata(7, 8, T::BYTE, V::Byte(living as i8)))
                            .unwrap();
                    }
                    "equipment" => {
                        assert_eq!(ev["slot"], "chest");
                        let item = (ev["item"] == "elytra")
                            .then(|| ghast_inventory::Stack::new(elytra, 1, 0));
                        e.inventory_mut().on_set_slot(0, 6, item);
                    }
                    other => panic!("{name}: event {other}"),
                }
            }
            let keys = input["keys"].as_str().unwrap();
            let has = |k: &str| keys.split(',').any(|n| n == k);
            let mut b = Keys(
                Controls {
                    forward: has("forward"),
                    back: has("back"),
                    left: has("left"),
                    right: has("right"),
                    jump: has("jump"),
                    sneak: has("sneak"),
                    sprint: has("sprint"),
                },
                has("use"),
            );
            e.core
                .force_look((f32v(&input["yaw"]), f32v(&input["pitch"])));
            e.note_inbound(t0);
            let sent_look = (e.core.sent.yaw, e.core.sent.pitch);
            e.tick(&mut b, t0);
            if name == "riptide_rain_minecart" {
                // A passenger's release answers false and launches nothing
                // (`TridentItem.releaseUsing`; the seat hides the launch from the packets).
                assert!(!e.sim.release_succeeded(), "{name} tick {k}: released");
            }
            let out = std::mem::take(e.outbound());
            // use_item carries the rotation of the tick's movement packet (the wire layer's
            // prepare_play), the rotation the real client sends.
            if let Some(u) = rec["packets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["name"] == "use_item")
            {
                use crate::version::ClientVersion;
                let mut wire = Wire::default();
                wire.set_last_look(sent_look.0, sent_look.1);
                Marker::prepare_play(&out, &mut wire);
                let mut enc = ghast_protocol::FrameEncoder::new();
                for o in out.iter().filter(|o| matches!(o, Outbound::UseItem { .. })) {
                    Marker::write_play(&mut enc, o, &mut wire).unwrap();
                }
                let frame = enc.out_mut().split().freeze();
                // ... then yaw and pitch (f32 big-endian) end the packet.
                let n = frame.len();
                let yaw = f32::from_be_bytes(frame[n - 8..n - 4].try_into().unwrap());
                let pitch = f32::from_be_bytes(frame[n - 4..].try_into().unwrap());
                assert_eq!(
                    (yaw.to_bits(), pitch.to_bits()),
                    (f32v(&u["yaw"]).to_bits(), f32v(&u["pitch"]).to_bits()),
                    "{name} tick {k}: use_item rotation"
                );
                uses += 1;
            }
            let got: Vec<Value> = out.iter().filter_map(&key_name).collect();
            let want: Vec<Value> = rec["packets"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(&golden)
                .collect();
            assert_eq!(got, want, "{name} tick {k}");
            packets += want.len();
            ticks_done += 1;
        }
    }
    eprintln!(
        "riptide through the engine: {cases} cases, {ticks_done} ticks, {packets} packets identical ({uses} use_item rotations)"
    );
    assert_eq!(cases, wanted.len());
    assert!(uses >= 10, "{uses}");
}

/// 26.1 entity collision and pushing through the engine (entity tracking on): the
/// hand-written cases of `tests/golden/<version>/entities.jsonl.gz` with their entities as real
/// `add_entity` / `teleport_entity` / `remove_entities` packets into the tracker, and every
/// fuzz case whose events this replay drives; every movement, `entity_action` and
/// `player_input` packet must equal the real client's.
#[test]
fn entities_match_the_oracle() {
    let (cases, fuzz) = ext_replay(
        "entities.jsonl.gz",
        &[
            "push_zombie",
            "push_crowd",
            "push_walk_into_mobs",
            "no_push_armor_stand_bat_parrot",
            "no_push_vex_ender_dragon",
            "boat_collide",
            "boat_push",
            "shulker_block",
            "minecart_near",
            "push_moving_zombie",
            "push_ladder",
            "push_spectator",
            "boat_stand_on",
            "push_spawned_in",
            "team_never",
            "team_push_own_team",
            "team_push_other_teams",
            "team_pusher_rules",
            "team_never_player_boat",
        ],
    );
    assert!(cases >= 13 && fuzz >= 5, "{cases} {fuzz}");
}

/// Shulker mobs (`shulker_mobs.jsonl.gz`) through the engine with entity tracking: shulkers
/// attached to every face open from their peek entity data (also scaled); the player collides
/// with the open shell and is moved by the opening one.
#[test]
fn shulker_mobs_match_the_oracle() {
    use std::io::BufRead;
    let path = format!(
        "{}/../../tests/golden/{GOLDEN}/shulker_mobs.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let Ok(f) = std::fs::File::open(&path) else {
        return;
    };
    let names: Vec<String> = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(&l.unwrap()).unwrap())
        .filter(|v| v["type"] == "scenario")
        .map(|v| v["name"].as_str().unwrap().to_owned())
        .collect();
    let hand: Vec<&str> = names.iter().map(String::as_str).collect();
    let (cases, _) = ext_replay_with("shulker_mobs.jsonl.gz", &hand, true);
    assert!(cases >= 45, "{cases} cases");
}

/// [`entities_match_the_oracle`] as `Interests::ENTITY_TRACKING` alone sets the tracker up
/// (no generic metadata store): the values physics,
/// pushes and collisions read do not come from the generic metadata store.
#[test]
fn entities_match_the_oracle_without_metadata() {
    let (cases, fuzz) = ext_replay_cfg(
        "entities.jsonl.gz",
        &[
            "push_zombie",
            "push_crowd",
            "push_walk_into_mobs",
            "no_push_armor_stand_bat_parrot",
            "no_push_vex_ender_dragon",
            "boat_collide",
            "boat_push",
            "shulker_block",
            "minecart_near",
            "push_moving_zombie",
            "push_ladder",
            "push_spectator",
            "boat_stand_on",
            "push_spawned_in",
            "team_never",
            "team_push_own_team",
            "team_push_other_teams",
            "team_pusher_rules",
            "team_never_player_boat",
        ],
        true,
        false,
    );
    assert!(cases >= 13 && fuzz >= 5, "{cases} {fuzz}");
}

/// 26.1 world border through the engine: `initialize` / `set_border_center` /
/// `set_border_size` / `set_border_lerp_size` packets into the world, the border stepping
/// after the entities (`tests/golden/<version>/border.jsonl.gz`).
#[test]
fn border_matches_the_oracle() {
    let (cases, fuzz) = ext_replay(
        "border.jsonl.gz",
        &[
            "border_shrinking",
            "border_growing",
            "border_static_changes",
            "border_outside",
        ],
    );
    assert!(cases >= 4 && fuzz >= 5, "{cases} {fuzz}");
}

/// 26.1 nether through the engine: the level facts (build height 0-255, fast lava) from the
/// synced `the_nether` dimension type (`tests/golden/<version>/nether.jsonl.gz`).
#[test]
fn nether_matches_the_oracle() {
    let (cases, fuzz) = ext_replay(
        "nether.jsonl.gz",
        &[
            "nether_lava_flow",
            "nether_lava_fall",
            "nether_low_world",
            "nether_top",
        ],
    );
    assert!(cases >= 4 && fuzz >= 5, "{cases} {fuzz}");
}

/// 26.1 boats through the engine (`tests/golden/<version>/boats.jsonl.gz`): boarding from
/// `set_passengers`, the boat's tick with its passenger, `steer_boat` / look / `vehicle_move`
/// packets, the server's `move_vehicle` answered at once; with entity tracking (the boat's
/// position from the tracker, other boats collide) and without (the boat known from its spawn
/// packet).
#[test]
fn boats_match_the_oracle() {
    let hand = [
        "boat_water_paddle",
        "boat_raft_turn_look",
        "boat_land",
        "boat_ice",
        "boat_drop_into_water",
        "boat_wall",
        "boat_flowing",
        "boat_under_water",
        "boat_slab_soul_sand",
        "boat_hits_boat",
        "boat_server_correction",
        "boat_dismount",
        // Boarded after the boat's first client tick (its watched status).
        "board_boat_crouching",
        "board_boat_swimming",
        "board_boat_gliding",
        "board_boat_crawling",
    ];
    let (cases, fuzz) = ext_replay_with("boats.jsonl.gz", &hand, true);
    assert!(cases >= 12 && fuzz >= 5, "{cases} {fuzz}");
    // Without the tracker: only the cases without other entities near the boat (the crouching
    // player stands against the boat's box before boarding).
    let alone: Vec<&str> = hand
        .iter()
        .copied()
        .filter(|n| !matches!(*n, "boat_hits_boat" | "board_boat_crouching"))
        .collect();
    let (cases, fuzz) = ext_replay_with("boats.jsonl.gz", &alone, false);
    assert!(cases >= 11 && fuzz >= 5, "{cases} {fuzz}");
}

/// Living mounts through the engine (`tests/golden/<version>/mounts.jsonl.gz`): boarding from
/// `set_passengers`, the saddle from `entity_equipment`, the tame and standing flags from
/// `set_entity_data`, the attributes from `update_attributes`; the horse's tick with its rider,
/// the jump bar and `start_riding_jump`, look / `vehicle_move` packets, the server's
/// `move_vehicle` answered at once; with entity tracking and without.
#[test]
fn mounts_match_the_oracle() {
    let hand = [
        "horse_walk",
        "horse_jump_charge",
        "horse_steps",
        "horse_water",
        "skeleton_horse_water",
        "zombie_horse_lava",
        "mule_grounds",
        "horse_low_ceiling",
        "horse_ledge",
        "horse_unsaddled",
        "horse_server_correction",
        "horse_rearing",
        "horse_attributes",
        // The boarding snaps the look to the mount's view (no mouse turn for 8 ticks).
        "board_snap_horse",
        "board_snap_horse_unsaddled",
        "board_snap_donkey",
        "board_snap_camel",
        "board_snap_skeleton_horse",
    ];
    let (cases, fuzz) = ext_replay_with("mounts.jsonl.gz", &hand, true);
    assert!(fuzz > 0, "{cases} cases, {fuzz} fuzz");
    let (cases, fuzz) = ext_replay_with("mounts.jsonl.gz", &hand, false);
    assert!(fuzz > 0, "{cases} cases, {fuzz} fuzz");
}

/// 26.x pigs and striders through the engine (`tests/golden/<version>/mounts_steer.jsonl.gz`):
/// the stick in either hand (the engine's inventory), boosts from the boost-time entity data,
/// saddles, server corrections, dismounts; with and without entity tracking.
#[test]
fn mounts_steer_match_the_oracle() {
    let hand = [
        "pig_walk",
        "pig_boost",
        "pig_offhand",
        "pig_steps",
        "pig_water",
        "pig_grounds",
        "pig_ledge",
        "pig_server_correction",
        "pig_dismount",
        "pig_fungus",
        "strider_lava",
        "strider_flowing_lava",
        "strider_water",
        "strider_boost",
        "strider_uncontrolled",
        "strider_sinks_in",
        "strider_correction",
        "strider_shore",
    ];
    let (cases, fuzz) = ext_replay_with("mounts_steer.jsonl.gz", &hand, true);
    assert!(fuzz > 0, "{cases} cases, {fuzz} fuzz");
    let (cases, fuzz) = ext_replay_with("mounts_steer.jsonl.gz", &hand, false);
    assert!(fuzz > 0, "{cases} cases, {fuzz} fuzz");
}

/// 26.x camels through the engine (`tests/golden/<version>/mounts_camel.jsonl.gz`): the game
/// time from `set_time`, the server's pose and dash entity data, dashes, sprinting, sitting and
/// standing up; with and without entity tracking.
#[test]
fn mounts_camel_match_the_oracle() {
    let hand = [
        "camel_walk",
        "camel_dash",
        "camel_sprint",
        "camel_sit",
        "camel_sitting_down",
        "camel_water",
        "camel_steps",
        "camel_low_ceiling",
        "camel_unsaddled",
        "camel_server",
    ];
    let (cases, fuzz) = ext_replay_with("mounts_camel.jsonl.gz", &hand, true);
    assert!(fuzz > 0, "{cases} cases, {fuzz} fuzz");
    let (cases, fuzz) = ext_replay_with("mounts_camel.jsonl.gz", &hand, false);
    assert!(fuzz > 0, "{cases} cases, {fuzz} fuzz");
}

/// 26.x happy ghasts through the engine (`tests/golden/<version>/mounts_ghast.jsonl.gz`): the
/// harness from `entity_equipment` (body slot), `STAYS_STILL` from `set_entity_data`, the seat
/// from `set_passengers` (armor stands as other passengers), flying speeds, corrections,
/// dismounts, standing on an unridden ghast; with and without entity tracking.
#[test]
fn mounts_ghast_match_the_oracle() {
    let hand = [
        "ghast_fly",
        "ghast_ground",
        "ghast_walls",
        "ghast_water",
        "ghast_grounds",
        "ghast_speed",
        "ghast_unharnessed",
        "ghast_stays_still",
        "ghast_harness_off",
        "ghast_second_seat",
        "ghast_first_of_two",
        "ghast_server_correction",
        "ghast_stand_on_top",
        "ghast_dismount",
    ];
    let (cases, fuzz) = ext_replay_with("mounts_ghast.jsonl.gz", &hand, true);
    assert!(
        cases >= hand.len() && fuzz > 0,
        "{cases} cases, {fuzz} fuzz"
    );
    // Without the tracker: the cases with the ghast as the only entity, and not standing on it
    // (the body of an unridden ghast is solid only with entity tracking).
    let alone: Vec<&str> = hand
        .iter()
        .copied()
        .filter(|n| {
            !matches!(
                *n,
                "ghast_second_seat" | "ghast_first_of_two" | "ghast_stand_on_top"
            )
        })
        .collect();
    let (cases, fuzz) = ext_replay_with("mounts_ghast.jsonl.gz", &alone, false);
    assert!(fuzz > 0, "{cases} cases, {fuzz} fuzz");
}

/// 26.x nautili through the engine (`tests/golden/<version>/mounts_nautilus.jsonl.gz`): tame
/// flags and `DASH` from `set_entity_data`, the saddle, the dash bar and `start_riding_jump`,
/// swimming, land, lava, corrections, dismounts; with and without entity tracking.
#[test]
fn mounts_nautilus_match_the_oracle() {
    let hand = [
        "nautilus_swim",
        "nautilus_dash",
        "nautilus_dash_echo",
        "nautilus_shore",
        "zombie_nautilus_swim",
        "nautilus_lava",
        "nautilus_obstacles",
        "nautilus_untamed",
        "nautilus_unsaddled",
        "nautilus_attributes",
        "nautilus_server_correction",
    ];
    let (cases, fuzz) = ext_replay_with("mounts_nautilus.jsonl.gz", &hand, true);
    assert!(
        cases >= hand.len() && fuzz > 0,
        "{cases} cases, {fuzz} fuzz"
    );
    let (cases, fuzz) = ext_replay_with("mounts_nautilus.jsonl.gz", &hand, false);
    assert!(fuzz > 0, "{cases} cases, {fuzz} fuzz");
}

/// 26.x two-passenger camels through the engine (`tests/golden/<version>/mounts_seat.jsonl.gz`):
/// the seat and the passenger count from `set_passengers`, the camel the player does not steer
/// where the tracker's interpolation of the server's teleports has it, hand-overs both ways;
/// with and without entity tracking (without it the armor stand in front is unknown).
#[test]
fn mounts_seat_match_the_oracle() {
    let hand = [
        "camel_back_seat",
        "camel_back_seat_sit",
        "camel_front_of_two",
        "camel_hand_over",
        "camel_back_dismount",
        "camel_husk_back_unsaddled",
    ];
    let (cases, fuzz) = ext_replay_with("mounts_seat.jsonl.gz", &hand, true);
    assert!(
        cases >= hand.len() && fuzz > 0,
        "{cases} cases, {fuzz} fuzz"
    );
    let (cases, _) = ext_replay_with("mounts_seat.jsonl.gz", &hand, false);
    assert!(cases >= hand.len(), "{cases} cases");
}

/// 26.x two-passenger boats through the engine (`tests/golden/<version>/boats_seat.jsonl.gz`):
/// the player behind (the boat the tracker interpolates, the passenger's yaw clamp, no
/// `steer_boat` / `vehicle_move`) or in front (paddling, its seat 0.2 forward), hand-overs.
#[test]
fn boats_seat_match_the_oracle() {
    let hand = [
        "boat_back_seat",
        "boat_front_of_two",
        "boat_hand_over",
        "raft_back_seat",
        "boat_back_seat_land",
        "boat_back_dismount",
    ];
    let (cases, fuzz) = ext_replay_with("boats_seat.jsonl.gz", &hand, true);
    assert!(
        cases >= hand.len() && fuzz > 0,
        "{cases} cases, {fuzz} fuzz"
    );
    let (cases, _) = ext_replay_with("boats_seat.jsonl.gz", &hand, false);
    assert!(cases >= hand.len(), "{cases} cases");
}

/// 26.x mounts boarded after something happened to them (`tests/golden/<version>/
/// mounts_board.jsonl.gz`): a camel's or nautilus' dash cooldown from the server's `DASH` run on
/// to the boarding, pig and strider boosts started before, a horse the server moved.
#[test]
fn mounts_board_match_the_oracle() {
    let hand = [
        "camel_board_after_dash",
        "camel_board_dash_expired",
        "camel_board_dash_first_tick",
        "nautilus_board_after_dash",
        "nautilus_board_dash_first_tick",
        "pig_board_boosted",
        "strider_board_boosted",
        "horse_board_moved",
    ];
    let (cases, _) = ext_replay_with("mounts_board.jsonl.gz", &hand, true);
    assert!(cases >= hand.len(), "{cases} cases");
    let (cases, _) = ext_replay_with("mounts_board.jsonl.gz", &hand, false);
    assert!(cases >= hand.len(), "{cases} cases");
}

/// The lab findings through the engine (`tests/golden/<version>/mounts_lab.jsonl.gz`): the
/// server's dismount teleport above the ground next to the mount (which pushes the player, with
/// entity tracking), the strider's square over a shallow lava pool onto grass with boosts, and
/// boarding every kind with the rider's yaw more than 180 degrees from the mount's.
#[test]
fn mounts_lab_match_the_oracle() {
    use std::io::BufRead;
    let path = format!(
        "{}/../../tests/golden/{GOLDEN}/mounts_lab.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(path).unwrap();
    let names: Vec<String> = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(Result::unwrap)
        .filter(|l| l.contains("\"type\":\"scenario\""))
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(&l).unwrap()["name"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let hand: Vec<&str> = names.iter().map(String::as_str).collect();
    let (cases, _) = ext_replay_with("mounts_lab.jsonl.gz", &hand, true);
    assert_eq!(cases, hand.len());
    // Without the tracker the mount the player left does not push it: only the cases where the
    // player lands clear of it.
    let clear: Vec<&str> = hand
        .iter()
        .copied()
        .filter(|n| !n.contains("_dismount_above_0") && !n.contains("dismount_above_lava"))
        .collect();
    let (cases, _) = ext_replay_with("mounts_lab.jsonl.gz", &clear, false);
    assert_eq!(cases, clear.len());
}

/// Mounts steered while they still interpolate (`tests/golden/<version>/
/// mounts_board_moving.jsonl.gz`, engine only: the interpolation is the tracker's): boarding a
/// nautilus, horse or camel the server is moving, taking a moving camel over from the back seat,
/// teleport-entity packets of the steered horse; `vehicle_move` carries the interpolation's
/// target while one runs. With and without entity tracking.
#[test]
fn mounts_board_moving_match_the_oracle() {
    let hand = [
        "nautilus_board_moving_0",
        "nautilus_board_moving_1",
        "horse_board_moving",
        "camel_board_moving",
        "camel_hand_over_moving",
        "horse_teleport_steered",
        "boat_board_moving",
        "boat_hand_over_moving",
        "boat_teleport_steered",
    ];
    let (cases, _) = ext_replay_with("mounts_board_moving.jsonl.gz", &hand, true);
    assert_eq!(cases, hand.len());
    let (cases, _) = ext_replay_with("mounts_board_moving.jsonl.gz", &hand, false);
    assert_eq!(cases, hand.len());
}

/// Mounts the server moved before the boarding (`tests/golden/<version>/mounts_wander.jsonl.gz`,
/// engine only): spawned standing (the add-entity's motion), walked, pushed by the player,
/// teleported with a delta, then boarded and ridden: the client's copy of the unridden mount
/// keeps its motion (decayed on ticks without an interpolation, cut under 0.003, pushed) and the
/// last position packet's ground flag, which the first ridden tick starts from. With and without
/// entity tracking (without it the player's push on the mount is missing: only the cases where
/// they never touch). `GHAST_WANDER=<file>`: a cached fuzz file instead (tracking only).
#[test]
fn mounts_wander_match_the_oracle() {
    wander_replay(
        &std::env::var("GHAST_WANDER").unwrap_or_else(|_| "mounts_wander.jsonl.gz".into()),
        std::env::var_os("GHAST_WANDER").is_none(),
    );
}

/// Lab finding D (`tests/golden/<version>/mounts_board_yaw.jsonl.gz`): boarding a mount or boat
/// the server moves in the boarding tick (the first `vehicle_move` carries the interpolation's
/// target) with the rider's yaw unwrapped past +-180 by whole turns, then steering it on: the
/// tick the interpolation ends sends the mount's own yaw, as vanilla does. With and without
/// entity tracking.
#[test]
fn mounts_board_yaw_match_the_oracle() {
    wander_replay("mounts_board_yaw.jsonl.gz", true);
}

/// Every case of a wander file through the engine with entity tracking, and (`apart`) the ones
/// without a push without it.
fn wander_replay(file: &str, apart: bool) {
    use std::io::BufRead;
    let file = file.to_owned();
    let path = if file.starts_with('/') {
        file.clone()
    } else {
        format!(
            "{}/../../tests/golden/{GOLDEN}/{file}",
            env!("CARGO_MANIFEST_DIR")
        )
    };
    let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let names: Vec<String> = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(Result::unwrap)
        .filter(|l| l.contains("\"type\":\"scenario\""))
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(&l).unwrap()["name"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let hand: Vec<&str> = names.iter().map(String::as_str).collect();
    let (cases, _) = ext_replay_with(&file, &hand, true);
    assert_eq!(cases, hand.len());
    if apart {
        let apart: Vec<&str> = hand
            .iter()
            .copied()
            .filter(|n| !n.contains("_pushed_"))
            .collect();
        let (cases, _) = ext_replay_with(&file, &apart, false);
        assert_eq!(cases, apart.len());
    }
}

/// 26.1 minecarts through the engine (`tests/golden/<version>/minecarts.jsonl.gz`): seated from
/// `set_passengers`, the cart's position after its own client tick (interpolating the
/// server's teleports), the passenger's tick on it; with and without entity tracking.
#[test]
fn minecarts_match_the_oracle() {
    let hand = [
        "cart_idle_keys",
        "cart_moved_by_server",
        "cart_into_wall",
        "cart_through_water",
        "cart_dismount",
    ];
    let (cases, fuzz) = ext_replay_with("minecarts.jsonl.gz", &hand, true);
    assert!(cases >= 5 && fuzz >= 5, "{cases} {fuzz}");
    let (cases, fuzz) = ext_replay_with("minecarts.jsonl.gz", &hand, false);
    assert!(cases >= 5 && fuzz >= 5, "{cases} {fuzz}");
}

/// Explosion pushes through the engine (the `explosion_*` cases of
/// `tests/golden/<version>/scenarios.jsonl.gz`): the knockback is added to the velocity when the
/// packet is handled, before the next tick; every packet equals the real client's.
#[test]
fn explosions_match_the_oracle() {
    let mut hand: Vec<String> = [
        "explosion_ground",
        "explosion_air_into_wall",
        "explosion_water",
        "explosion_creative_flying",
        "explosion_velocity_same_tick",
        "explosion_tiny",
    ]
    .map(String::from)
    .into();
    hand.extend((0..12).map(|i| format!("explosion_random_{i}")));
    let hand: Vec<&str> = hand.iter().map(String::as_str).collect();
    let (cases, _) = ext_replay_with("scenarios.jsonl.gz", &hand, false);
    assert_eq!(cases, hand.len());
}

/// Replays the hand-written cases `hand` and the fuzz cases whose events it drives (entities,
/// border, own velocity) of a 26.1 oracle file through the engine; returns (cases, fuzz).
fn ext_replay(file: &str, hand: &[&str]) -> (usize, usize) {
    ext_replay_with(file, hand, true)
}

/// [`ext_replay`] with or without entity tracking.
pub(super) fn ext_replay_with(file: &str, hand: &[&str], tracking: bool) -> (usize, usize) {
    ext_replay_cfg(file, hand, tracking, true)
}

/// [`ext_replay_with`], the tracker with or without the generic metadata store
/// (`Interests::ENTITY_TRACKING` alone: without).
fn ext_replay_cfg(file: &str, hand: &[&str], tracking: bool, metadata: bool) -> (usize, usize) {
    use golden::{ext_of, player_of};
    use proto::play::clientbound as cb;
    use serde_json::Value;
    use std::io::BufRead;
    // An absolute path: a cached oracle file (`oracle/cache/<version>/...`).
    let path = if file.starts_with('/') {
        file.to_owned()
    } else {
        format!(
            "{}/../../tests/golden/{GOLDEN}/{file}",
            env!("CARGO_MANIFEST_DIR")
        )
    };
    let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    // Streamed: one case (its scenario line and its ticks) in memory at a time (a cached fuzz
    // file has 200,000 tick lines; parsed whole it took gigabytes).
    let mut src = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .peekable();
    let f64v = |v: &Value| f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    let f32v = |v: &Value| f32::from_bits(u32::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    fn body<P: ghast_protocol::Packet + ghast_protocol::Encode>(p: &P) -> bytes::Bytes {
        let mut enc = ghast_protocol::FrameEncoder::new();
        enc.write_packet(p).unwrap();
        let out = enc.out_mut().split().freeze();
        let mut r = &out[..];
        for _ in 0..2 {
            while r[0] & 0x80 != 0 {
                r = &r[1..];
            }
            r = &r[1..];
        }
        bytes::Bytes::copy_from_slice(r)
    }
    let v3 = |v: &Value| [f64v(&v[0]), f64v(&v[1]), f64v(&v[2])];
    let bits = |p: [f64; 3]| [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
    let key_name = |o: &Outbound| -> Option<Value> {
        Some(match *o {
            Outbound::Move(MovePacket::Position {
                pos,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "position",
                    bits([pos.x, pos.y, pos.z]),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::PositionLook {
                pos,
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "position_look",
                    bits([pos.x, pos.y, pos.z]),
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Look {
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "look",
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Flying {
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!(["flying", on_ground, horizontal_collision])
            }
            Outbound::RidingJump { strength, .. } => {
                serde_json::json!(["entity_action", "start_riding_jump", strength])
            }
            Outbound::EntityAction { action, .. } => serde_json::json!([
                "entity_action",
                match action {
                    EntityAction::StartSprinting => "start_sprinting",
                    EntityAction::StopSprinting => "stop_sprinting",
                    EntityAction::StartFallFlying => "start_fall_flying",
                    _ => "other",
                }
            ]),
            Outbound::VehicleMove {
                pos,
                yaw,
                pitch,
                on_ground,
            } => serde_json::json!([
                "vehicle_move",
                bits([pos.x, pos.y, pos.z]),
                yaw.to_bits(),
                pitch.to_bits(),
                on_ground
            ]),
            Outbound::SteerBoat { left, right } => {
                serde_json::json!(["steer_boat", left, right])
            }
            Outbound::PlayerInput(c) => serde_json::json!([
                "player_input",
                [
                    c.forward, c.back, c.left, c.right, c.jump, c.sneak, c.sprint
                ]
            ]),
            _ => return None,
        })
    };
    let golden = |p: &Value| -> Option<Value> {
        let (og, hc) = (&p["on_ground"], &p["horizontal_collision"]);
        Some(match p["name"].as_str().unwrap() {
            "position" => serde_json::json!(["position", bits(v3(&p["pos"])), og, hc]),
            "position_look" => serde_json::json!([
                "position_look",
                bits(v3(&p["pos"])),
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "look" => serde_json::json!([
                "look",
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "flying" => serde_json::json!(["flying", og, hc]),
            "vehicle_move" => serde_json::json!([
                "vehicle_move",
                bits(v3(&p["pos"])),
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og
            ]),
            "steer_boat" => serde_json::json!(["steer_boat", p["left"], p["right"]]),
            "entity_action" if p["action_name"] == "start_riding_jump" => {
                serde_json::json!(["entity_action", p["action_name"], p["data"]])
            }
            "entity_action" => serde_json::json!(["entity_action", p["action_name"]]),
            "player_input" => {
                let i = &p["input"];
                serde_json::json!([
                    "player_input",
                    [
                        i["forward"],
                        i["backward"],
                        i["left"],
                        i["right"],
                        i["jump"],
                        i["shift"],
                        i["sprint"]
                    ]
                ])
            }
            _ => return None,
        })
    };
    struct Keys(Controls);
    impl Behavior for Keys {
        fn name(&self) -> &str {
            "entities-replay"
        }
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            ctx.set_controls(self.0);
        }
    }
    let spawn = |e: &mut Engine<Box<dyn Sim>>, ev: &Value| {
        let name = ev["entity"].as_str().unwrap();
        let ty = data::entity_by_name(name).unwrap().id;
        let [x, y, z] = v3(&ev["pos"]);
        let id = ev["id"].as_i64().unwrap() as i32;
        let yaw = (f32v(&ev["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
        let raw = RawPacket {
            id: cb::id::SPAWN_ENTITY,
            body: body(&cb::SpawnEntity {
                entity_id: id,
                // The oracle's UUID (`Ext.spawn`): its string is the scoreboard name teams use.
                object_uuid: uuid::Uuid::from_u64_pair(0x65_6e74, id as u64),
                r#type: i32::from(ty),
                x,
                y,
                z,
                velocity: ghast_protocol::types::LpVec3::ZERO,
                pitch: 0,
                yaw,
                // (the head yaw: `Ext.spawn` sends the yaw, which a boarding snap reads)
                head_pitch: yaw,
                object_data: 0,
            }),
        };
        e.sim.world_packet(&raw).unwrap();
    };
    let wanted = hand;
    let (mut cases, mut fuzz_cases, mut ticks_done, mut packets) = (0, 0, 0, 0);
    let (mut jumps, mut dash_ticks) = (0usize, 0usize);
    let mut failed = Vec::new();
    while let Some(head) = src.next() {
        let mut lines = vec![head];
        while src.peek().is_some_and(|l| l["type"] == "tick") {
            lines.push(src.next().unwrap());
        }
        let mut i = 0;
        while i < lines.len() {
            let sc = &lines[i];
            let name = sc["name"].as_str().unwrap().to_owned();
            let mut ticks = Vec::new();
            i += 1;
            while i < lines.len() && lines[i]["type"] == "tick" {
                ticks.push(&lines[i]);
                i += 1;
            }
            // Fuzz cases whose events this replay drives (entities only), plain setup.
            let plain = ticks.iter().all(|t| {
                t["input"]["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .all(|ev| {
                        matches!(
                            ev["type"].as_str(),
                            Some(
                                "spawn"
                                    | "entity_move"
                                    | "remove_entity"
                                    | "border_center"
                                    | "border_size"
                                    | "border_lerp"
                                    | "velocity"
                                    | "ride"
                                    | "vehicle_move"
                                    | "entity_equipment"
                                    | "horse_flags"
                                    | "shulker_data"
                                    | "entity_attribute"
                                    | "hand"
                                    | "boost"
                                    | "stays_still"
                                    | "tame_flags"
                                    | "dash"
                                    | "game_time"
                                    | "camel_pose"
                                    | "camel_dash"
                            )
                        ) || (ev["type"] == "equipment" && ev["slot"] == "offhand")
                    })
            }) && sc["setup"]["ext"].as_object().is_none_or(|x| {
                x.keys()
                    .all(|k| matches!(k.as_str(), "entities" | "border" | "dimension"))
            });
            // Without the tracker only cases where the ridden boat is the only entity.
            let alone = tracking
                || (sc["setup"]["ext"]["entities"]
                    .as_array()
                    .is_some_and(|l| l.len() <= 1)
                    && ticks.iter().all(|t| {
                        t["input"]["events"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .all(|ev| ev["type"] != "spawn")
                    }));
            let fuzz = name.starts_with("fuzz") && plain && alone;
            if !wanted.contains(&name.as_str()) && !fuzz {
                continue;
            }
            cases += 1;
            fuzz_cases += usize::from(fuzz);
            let setup = &sc["setup"];
            let mut o = opts(GAME);
            o.inventory = INVENTORY;
            let nether = setup["ext"]["dimension"] == "the_nether";
            let sim = if nether {
                ModernSim::test_nether()
            } else {
                // The oracle player's name: team membership for the push rules.
                ModernSim::test_overworld_with(&crate::sim::SimOptions {
                    profile_name: Some("oracle".into()),
                    ..Default::default()
                })
            };
            let mut e: Engine<Box<dyn Sim>> = Engine::new(o, Box::new(sim));
            e.handle(Inbound::JoinGame(JoinGame {
                entity_id: 7,
                game_mode: match setup["game_mode"].as_str().unwrap() {
                    "spectator" => GameMode::Spectator,
                    "creative" => GameMode::Creative,
                    "adventure" => GameMode::Adventure,
                    _ => GameMode::Survival,
                },
                dimension: "0".into(),
                hardcore: false,
                dimension_nbt: None,
                respawn_screen: true,
            }));
            e.sim.test_set_own_id(7);
            e.sim.set_entities(tracking.then(|| {
                ghast_entity::Config::default()
                    .with_metadata(metadata)
                    .with_equipment(false)
                    .with_effects(false)
                    .with_events(false)
            }));
            if setup["ext"]["chest"] == "elytra" {
                let elytra = inv::item_id("elytra").unwrap();
                e.inventory_mut().on_set_slot(
                    0,
                    6,
                    Some(ghast_inventory::Stack::new(elytra, 1, 0)),
                );
            }
            // The chunk window around the spawn (far cases).
            let (cx, cz) = (
                (f64v(&setup["pos"][0]).floor() as i32) >> 4,
                (f64v(&setup["pos"][2]).floor() as i32) >> 4,
            );
            e.sim
                .world_packet(&RawPacket {
                    id: cb::id::UPDATE_VIEW_POSITION,
                    body: body(&cb::UpdateViewPosition {
                        chunk_x: cx,
                        chunk_z: cz,
                    }),
                })
                .unwrap();
            for r in sc["loaded_chunks"].as_array().unwrap() {
                let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
                for x in r[0]..=r[2] {
                    for z in r[1]..=r[3] {
                        let raw = if nether {
                            chunk_sections(x, z, 16, 3)
                        } else {
                            chunk(x, z)
                        };
                        e.sim.world_packet(&raw).unwrap();
                    }
                }
            }
            // The test chunks have a stone layer at y 63; the oracle world is air outside the
            // fills, which come in order (a later fill overwrites an earlier one).
            {
                for r in sc["loaded_chunks"].as_array().unwrap() {
                    let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
                    for x in r[0] * 16..r[2] * 16 + 16 {
                        for z in r[1] * 16..r[3] * 16 + 16 {
                            e.sim.predict_air(x, 63, z);
                        }
                    }
                }
            }
            for fill in sc["fills"].as_array().unwrap() {
                let v: Vec<i64> = (0..7).map(|k| fill[k].as_i64().unwrap()).collect();
                // The fill's value is the raw 26.1 state id.
                let id = v[6] as u16;
                for x in v[0]..=v[3] {
                    for y in v[1]..=v[4] {
                        for z in v[2]..=v[5] {
                            let pos =
                                ((x & 0x3FF_FFFF) << 38) | ((z & 0x3FF_FFFF) << 12) | (y & 0xFFF);
                            let mut b = pos.to_be_bytes().to_vec();
                            let mut st = u32::from(id);
                            loop {
                                let byte = (st & 0x7f) as u8;
                                st >>= 7;
                                if st == 0 {
                                    b.push(byte);
                                    break;
                                }
                                b.push(byte | 0x80);
                            }
                            e.sim
                                .world_packet(&RawPacket {
                                    id: cb::id::BLOCK_CHANGE,
                                    body: bytes::Bytes::from(b),
                                })
                                .unwrap();
                        }
                    }
                }
            }
            e.handle(Inbound::Teleport(Teleport {
                x: f64v(&setup["pos"][0]),
                y: f64v(&setup["pos"][1]),
                z: f64v(&setup["pos"][2]),
                yaw: f32v(&setup["yaw"]),
                pitch: f32v(&setup["pitch"]),
                teleport_id: None,
                ..Default::default()
            }));
            let p = player_of(sc, ticks[0]);
            e.sim.test_set_modern(p, ext_of(sc, ticks[0]));
            // Spawned after the player: they tick after it.
            for ev in setup["ext"]["entities"].as_array().into_iter().flatten() {
                spawn(&mut e, ev);
            }
            e.core.pose.pos = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
            e.core.pose.yaw = p.yaw;
            e.core.pose.pitch = p.pitch;
            e.core.level.started = true;
            e.core.test_set_loaded();
            e.core.ready = true;
            e.outbound().clear();
            let t0 = Instant::now();
            let mut teleports = 0i32;
            for (k, rec) in ticks.iter().enumerate().skip(1) {
                let input = &rec["input"];
                let mut no_turn = false;
                for ev in input["events"].as_array().into_iter().flatten() {
                    match ev["type"].as_str().unwrap() {
                        "spawn" => spawn(&mut e, ev),
                        "entity_move" => {
                            let [x, y, z] = v3(&ev["pos"]);
                            let raw = RawPacket {
                                id: cb::id::ENTITY_TELEPORT,
                                body: body(&cb::EntityTeleport {
                                    entity_id: ev["id"].as_i64().unwrap() as i32,
                                    x,
                                    y,
                                    z,
                                    dx: 0.0,
                                    dy: 0.0,
                                    dz: 0.0,
                                    yaw: f32v(&ev["yaw"]),
                                    pitch: 0.0,
                                    flags: cb::PositionUpdateRelatives(0),
                                    on_ground: ev["on_ground"].as_bool().unwrap(),
                                }),
                            };
                            e.sim.world_packet(&raw).unwrap();
                        }
                        "border_center" => {
                            let raw = RawPacket {
                                id: cb::id::WORLD_BORDER_CENTER,
                                body: body(&cb::WorldBorderCenter {
                                    x: f64v(&ev["x"]),
                                    z: f64v(&ev["z"]),
                                }),
                            };
                            e.sim.world_packet(&raw).unwrap();
                        }
                        "border_size" => {
                            let raw = RawPacket {
                                id: cb::id::WORLD_BORDER_SIZE,
                                body: body(&cb::WorldBorderSize {
                                    diameter: f64v(&ev["size"]),
                                }),
                            };
                            e.sim.world_packet(&raw).unwrap();
                        }
                        "border_lerp" => {
                            let raw = RawPacket {
                                id: cb::id::WORLD_BORDER_LERP_SIZE,
                                body: body(&cb::WorldBorderLerpSize {
                                    old_diameter: f64v(&ev["from"]),
                                    new_diameter: f64v(&ev["to"]),
                                    speed: ev["ticks"].as_i64().unwrap(),
                                }),
                            };
                            e.sim.world_packet(&raw).unwrap();
                        }
                        "velocity" => {
                            // set_entity_motion: 1/8000 units through the LpVec3 codec.
                            let c = |k: &str| ev[k].as_f64().unwrap() / 8000.0;
                            let [x, y, z] = golden::lpvec3([c("x"), c("y"), c("z")]);
                            e.handle(Inbound::Velocity {
                                entity_id: 7,
                                motion: Vec3::new(x, y, z),
                            });
                        }
                        "explosion" if GAME.protocol() >= 778 => {
                            // 26.4: add_entity_motion to the player (the LpVec3 codec), then
                            // the explosion packet without a knockback.
                            let k = &ev["knockback"];
                            let [x, y, z] = golden::lpvec3([f64v(&k[0]), f64v(&k[1]), f64v(&k[2])]);
                            e.handle(Inbound::AddVelocity {
                                entity_id: 7,
                                impulse: Vec3::new(x, y, z),
                            });
                        }
                        "explosion" => {
                            // The explosion packet's player knockback (plain doubles).
                            let k = &ev["knockback"];
                            e.handle(Inbound::ExplosionPush(Vec3::new(
                                f64v(&k[0]),
                                f64v(&k[1]),
                                f64v(&k[2]),
                            )));
                        }
                        "ride" => {
                            // The oracle's player is entity 1, ours 7.
                            let passengers = ev["passengers"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|v| match v.as_i64().unwrap() as i32 {
                                    1 => 7,
                                    x => x,
                                })
                                .collect();
                            let raw = RawPacket {
                                id: cb::id::SET_PASSENGERS,
                                body: body(&cb::SetPassengers {
                                    entity_id: ev["vehicle"].as_i64().unwrap() as i32,
                                    passengers,
                                }),
                            };
                            e.sim.world_packet(&raw).unwrap();
                        }
                        "vehicle_move" => {
                            let [x, y, z] = v3(&ev["pos"]);
                            let raw = RawPacket {
                                id: cb::id::VEHICLE_MOVE,
                                body: body(&cb::VehicleMove {
                                    x,
                                    y,
                                    z,
                                    yaw: f32v(&ev["yaw"]),
                                    pitch: f32v(&ev["pitch"]),
                                }),
                            };
                            e.sim.world_packet(&raw).unwrap();
                            // The client sends handleMoveVehicle's answer at once.
                            if let Some(o) = e.sim.take_reply() {
                                e.outbound().push(o);
                            }
                        }
                        "entity_equipment" => {
                            // entity id, slot 7 (saddle) or 6 (body: a happy ghast's harness),
                            // then the stack: count, item, no component changes.
                            let slot = match ev["slot"].as_str() {
                                Some("saddle") => 7,
                                Some("body") => 6,
                                other => panic!("{name}: equipment slot {other:?}"),
                            };
                            let mut b = Vec::new();
                            let varint = |b: &mut Vec<u8>, mut v: u32| loop {
                                let byte = (v & 0x7f) as u8;
                                v >>= 7;
                                if v == 0 {
                                    b.push(byte);
                                    break;
                                }
                                b.push(byte | 0x80);
                            };
                            varint(&mut b, ev["id"].as_i64().unwrap() as u32);
                            b.push(slot);
                            match ev["item"].as_str() {
                                Some(item) => {
                                    varint(&mut b, 1);
                                    varint(&mut b, inv::item_id(item).unwrap() as u32);
                                    varint(&mut b, 0);
                                    varint(&mut b, 0);
                                }
                                None => varint(&mut b, 0),
                            }
                            e.sim
                                .world_packet(&RawPacket {
                                    id: cb::id::ENTITY_EQUIPMENT,
                                    body: bytes::Bytes::from(b),
                                })
                                .unwrap();
                        }
                        "shulker_data" => {
                            // set_entity_data: the attach face (index 16, a direction, type 12)
                            // and the peek (index 17, a byte, type 0), each when sent.
                            let id = ev["id"].as_i64().unwrap() as u8;
                            assert!(id < 0x80);
                            let mut b = vec![id];
                            let (face, peek) =
                                (ev["face"].as_i64().unwrap(), ev["peek"].as_i64().unwrap());
                            if face >= 0 {
                                b.extend([16, 12, face as u8]);
                            }
                            if peek >= 0 {
                                b.extend([17, 0, peek as u8]);
                            }
                            b.push(0xff);
                            e.sim
                                .world_packet(&RawPacket {
                                    id: cb::id::ENTITY_METADATA,
                                    body: bytes::Bytes::from(b),
                                })
                                .unwrap();
                        }
                        "horse_flags" => {
                            // set_entity_data: index 18 (AbstractHorse.DATA_ID_FLAGS), a byte (type 0).
                            let id = ev["id"].as_i64().unwrap() as u8;
                            assert!(id < 0x80);
                            let flags = ev["flags"].as_i64().unwrap() as u8;
                            e.sim
                                .world_packet(&RawPacket {
                                    id: cb::id::ENTITY_METADATA,
                                    body: bytes::Bytes::from(vec![id, 18, 0, flags, 0xff]),
                                })
                                .unwrap();
                        }
                        "stays_still" | "dash" | "tame_flags" => {
                            // set_entity_data at the oracle's index of the accessor: a boolean
                            // (type 8: STAYS_STILL, DASH) or a byte (type 0: the tame flags).
                            let id = ev["id"].as_i64().unwrap() as u8;
                            assert!(id < 0x80);
                            let index = ev["index"].as_i64().unwrap() as u8;
                            // The sim's `meta` indices (HappyGhast.STAYS_STILL, AbstractNautilus.DASH,
                            // TamableAnimal.DATA_FLAGS_ID; the same on 26.1 - 26.3).
                            let want = match ev["type"].as_str().unwrap() {
                                "stays_still" => 19,
                                "dash" => 20,
                                _ => 18,
                            };
                            assert_eq!(index, want, "{name}: entity data index of {}", ev["type"]);
                            let body = match ev["type"].as_str().unwrap() {
                                "stays_still" => {
                                    vec![id, index, 8, u8::from(ev["still"] == true), 0xff]
                                }
                                "dash" => vec![id, index, 8, u8::from(ev["dash"] == true), 0xff],
                                _ => vec![id, index, 0, ev["flags"].as_i64().unwrap() as u8, 0xff],
                            };
                            e.sim
                                .world_packet(&RawPacket {
                                    id: cb::id::ENTITY_METADATA,
                                    body: bytes::Bytes::from(body),
                                })
                                .unwrap();
                        }
                        "hand" | "equipment" => {
                            // The selected hotbar slot (0) or the off hand, as set_slot sets them.
                            let slot = if ev["type"] == "hand" { 36 } else { 45 };
                            assert!(ev["type"] == "hand" || ev["slot"] == "offhand");
                            let stack = ev["item"].as_str().map(|n| {
                                ghast_inventory::Stack::new(inv::item_id(n).unwrap(), 1, 0)
                            });
                            e.core.inv.on_set_slot(0, slot, stack);
                        }
                        "game_time" => {
                            let raw = RawPacket::from_packet(&cb::UpdateTime {
                                age: ev["time"].as_i64().unwrap(),
                                clock_updates: vec![],
                            })
                            .unwrap();
                            e.sim.world_packet(&raw).unwrap();
                        }
                        "camel_pose" | "camel_dash" => {
                            // set_entity_data: DATA_POSE (6, a pose: 20) and LAST_POSE_CHANGE_TICK
                            // (20, a varlong: 2), or DASH (19, a boolean: 8).
                            let id = ev["id"].as_i64().unwrap() as u8;
                            assert!(id < 0x80);
                            let varint = |b: &mut Vec<u8>, mut v: u64| loop {
                                let byte = (v & 0x7f) as u8;
                                v >>= 7;
                                if v == 0 {
                                    b.push(byte);
                                    break;
                                }
                                b.push(byte | 0x80);
                            };
                            let mut b = vec![id];
                            if ev["type"] == "camel_pose" {
                                b.extend([6, 20]);
                                varint(&mut b, if ev["sitting"] == true { 10 } else { 0 });
                                b.extend([20, 2]);
                                varint(&mut b, ev["tick"].as_i64().unwrap() as u64);
                            } else {
                                b.extend([19, 8, u8::from(ev["on"] == true)]);
                            }
                            b.push(0xff);
                            e.sim
                                .world_packet(&RawPacket {
                                    id: cb::id::ENTITY_METADATA,
                                    body: bytes::Bytes::from(b),
                                })
                                .unwrap();
                        }
                        "boost" => {
                            // set_entity_data: index 18 (DATA_BOOST_TIME), an int (type 1, varint).
                            let id = ev["id"].as_i64().unwrap() as u8;
                            assert!(id < 0x80);
                            let mut b = vec![id, 18, 1];
                            let mut v = ev["total"].as_i64().unwrap() as u32;
                            loop {
                                let byte = (v & 0x7f) as u8;
                                v >>= 7;
                                if v == 0 {
                                    b.push(byte);
                                    break;
                                }
                                b.push(byte | 0x80);
                            }
                            b.push(0xff);
                            e.sim
                                .world_packet(&RawPacket {
                                    id: cb::id::ENTITY_METADATA,
                                    body: bytes::Bytes::from(b),
                                })
                                .unwrap();
                        }
                        "teleport" => {
                            // The server's player position packet (flags as on the wire).
                            let [x, y, z] = v3(&ev["pos"]);
                            let flags = ev["flags"].as_i64().unwrap_or(0) as u32;
                            let d = ev.get("delta").map_or([0.0; 3], v3);
                            teleports += 1;
                            e.handle(Inbound::Teleport(Teleport {
                                x,
                                y,
                                z,
                                yaw: f32v(&ev["yaw"]),
                                pitch: f32v(&ev["pitch"]),
                                flags: (flags & 0x1f) as i8,
                                teleport_id: Some(teleports),
                                relative: flags,
                                delta: Vec3::new(d[0], d[1], d[2]),
                            }));
                        }
                        "entity_packet" => {
                            // A server entity packet as the oracle's client got it (wire bytes).
                            let id = match ev["packet"].as_str().unwrap() {
                                "add_entity" => cb::id::SPAWN_ENTITY,
                                "set_entity_motion" => cb::id::ENTITY_VELOCITY,
                                "move_entity_pos" => cb::id::REL_ENTITY_MOVE,
                                "move_entity_rot" => cb::id::ENTITY_LOOK,
                                "move_entity_pos_rot" => cb::id::ENTITY_MOVE_LOOK,
                                "entity_position_sync" => cb::id::SYNC_ENTITY_POSITION,
                                "teleport_entity" => cb::id::ENTITY_TELEPORT,
                                "rotate_head" => cb::id::ENTITY_HEAD_ROTATION,
                                other => panic!("{name}: entity packet {other}"),
                            };
                            let hex = ev["hex"].as_str().unwrap();
                            let b: Vec<u8> = (0..hex.len())
                                .step_by(2)
                                .map(|k| u8::from_str_radix(&hex[k..k + 2], 16).unwrap())
                                .collect();
                            e.sim
                                .world_packet(&RawPacket {
                                    id,
                                    body: bytes::Bytes::from(b),
                                })
                                .unwrap();
                        }
                        "entity_attribute" if ev["attribute"] == "scale" => {
                            // The tracker reads the scale from the wire packet.
                            let raw = RawPacket {
                                id: cb::id::ENTITY_UPDATE_ATTRIBUTES,
                                body: body(&cb::EntityUpdateAttributes {
                                    entity_id: ev["id"].as_i64().unwrap() as i32,
                                    properties: vec![cb::EntityUpdateAttributesProperties {
                                        key: cb::EntityUpdateAttributesPropertiesKey::GENERIC_SCALE,
                                        value: f64v(&ev["base"]),
                                        modifiers: Vec::new(),
                                    }],
                                }),
                            };
                            e.sim.world_packet(&raw).unwrap();
                        }
                        "entity_attribute" => {
                            let name = ev["attribute"].as_str().unwrap();
                            let name: &'static str = Box::leak(name.to_owned().into_boxed_str());
                            e.handle(Inbound::Attributes {
                                entity_id: ev["id"].as_i64().unwrap() as i32,
                                attributes: vec![crate::common::AttributeUpdate {
                                    name,
                                    base: f64v(&ev["base"]),
                                    modifiers: Vec::new(),
                                }],
                            });
                        }
                        "remove_entity" => {
                            let raw = RawPacket {
                                id: cb::id::ENTITY_DESTROY,
                                body: body(&cb::EntityDestroy {
                                    entity_ids: vec![ev["id"].as_i64().unwrap() as i32],
                                }),
                            };
                            e.sim.world_packet(&raw).unwrap();
                        }
                        "team" => {
                            // set_player_team as the version's server codec wrote it.
                            let hex = ev["body"].as_str().unwrap();
                            let bytes: Vec<u8> = (0..hex.len())
                                .step_by(2)
                                .map(|k| u8::from_str_radix(&hex[k..k + 2], 16).unwrap())
                                .collect();
                            let raw = RawPacket {
                                id: cb::id::TEAMS,
                                body: bytes.into(),
                            };
                            e.sim.world_packet(&raw).unwrap();
                        }
                        // No mouse turn this tick: the look the packets left (a boarding snap).
                        "no_turn" => no_turn = true,
                        other => panic!("{name}: event {other}"),
                    }
                }
                let keys = input["keys"].as_str().unwrap();
                let has = |k: &str| keys.split(',').any(|n| n == k);
                let mut b = Keys(Controls {
                    forward: has("forward"),
                    back: has("back"),
                    left: has("left"),
                    right: has("right"),
                    jump: has("jump"),
                    sneak: has("sneak"),
                    sprint: has("sprint"),
                });
                if !no_turn {
                    e.core
                        .force_look((f32v(&input["yaw"]), f32v(&input["pitch"])));
                }
                e.note_inbound(t0);
                e.tick(&mut b, t0);
                let out = std::mem::take(e.outbound());
                let got: Vec<Value> = out.iter().filter_map(&key_name).collect();
                let want: Vec<Value> = rec["packets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(&golden)
                    .collect();
                if got != want {
                    failed.push(format!("{name} tick {k}: got {got:?} want {want:?}"));
                    break;
                }
                // `TickContext::mount_jump`: the released bar is the one sent.
                let rule = crate::common::BarToStrength::Floor;
                match crate::common::check_mount_jump(e.sim.mount_jump(), &out, rule) {
                    Ok(released) => jumps += usize::from(released),
                    Err(m) => {
                        failed.push(format!("{name} tick {k}: {m}"));
                        break;
                    }
                }
                if e.sim.mount_jump().is_some_and(|j| j.dash_cooldown > 0) {
                    dash_ticks += 1;
                }
                packets += want.len();
                ticks_done += 1;
            }
        }
    }
    eprintln!(
        "{file} through the engine: {cases} cases ({fuzz_cases} fuzz), {ticks_done} ticks, {packets} packets identical, {jumps} jump bar releases, {dash_ticks} dash cooldown ticks"
    );
    assert!(
        failed.is_empty(),
        "{file}: {} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
    assert_eq!(cases - fuzz_cases, wanted.len());
    (cases, fuzz_cases)
}

/// 26.1 item use from the stack's components (`item_use`): which items have a use state,
/// the effects fed to the movement while using, the stop when the item changes.
#[test]
fn item_use_facts() {
    use ghast_inventory::{Inventory, Stack};
    let pre_tick = |using| crate::sim::PreTick {
        using,
        released: None,
        controls: Controls::NONE,
        look: (0.0, 0.0),
        creative: false,
    };
    let id = |n| inv::item_id(n).unwrap();
    let mut inv = Inventory::new(INVENTORY).unwrap();
    let mut sim = ModernSim::test_overworld();
    let facts = |inv: &Inventory, sim: &ModernSim| held_item(inv, sim).unwrap();
    // A stick has no use state; bread is eaten below a full bar; a shield blocks.
    inv.on_set_slot(0, 36, Some(Stack::new(id("stick"), 1, 0)));
    assert!(!facts(&inv, &sim).usable);
    inv.on_set_slot(0, 36, Some(Stack::new(id("bread"), 3, 0)));
    let f = facts(&inv, &sim);
    assert!(f.usable && f.food && !f.always_edible);
    inv.on_set_slot(0, 36, Some(Stack::new(id("golden_apple"), 1, 0)));
    assert!(facts(&inv, &sim).always_edible);
    inv.on_set_slot(0, 36, Some(Stack::new(id("shield"), 1, 0)));
    let shield = u16::try_from(id("shield")).unwrap();
    assert!(facts(&inv, &sim).usable && !facts(&inv, &sim).food);
    // While using: the stack's use_effects (vanilla default: no sprint, x0.2) ...
    assert!(sim.pre_tick(&inv, &pre_tick(Some((false, shield)))));
    assert_eq!(sim.use_effects_now(), Some((false, 0.2)));
    assert!(sim.pre_tick(&inv, &pre_tick(None)));
    assert_eq!(sim.use_effects_now(), None);
    // ... and the use stops when the hand no longer holds that item.
    inv.on_set_slot(0, 36, Some(Stack::new(id("stick"), 1, 0)));
    assert!(!sim.pre_tick(&inv, &pre_tick(Some((false, shield)))));
    assert!(!sim.pre_tick(&inv, &pre_tick(Some((true, shield)))));
}

/// The same through the version's tracker and `pick_target` (entity range 3,
/// block range 4.5, no pick margin).
#[test]
fn entity_pick() {
    use proto::play::clientbound::id;
    use std::cell::Cell;
    let raw = |id: i32, b: Vec<u8>| RawPacket {
        id,
        body: bytes::Bytes::from(b),
    };
    let zombie = |eid: u8, x: f64| {
        // entity id, uuid, type (zombie, var-int), x y z, zero velocity, pitch yaw head, data.
        let mut b = vec![eid];
        b.extend((0x1000u128 + u128::from(eid)).to_be_bytes());
        let ty = data::entity_by_name("zombie").unwrap().id;
        b.extend([(ty & 0x7f) as u8 | 0x80, (ty >> 7) as u8]);
        for v in [x, 64.0, 8.5] {
            b.extend(v.to_be_bytes());
        }
        b.extend([0, 0, 0, 0, 0]);
        raw(id::SPAWN_ENTITY, b)
    };
    let mut e = engine(GAME);
    join(&mut e);
    e.sim.set_entities(Some(ghast_entity::Config::default()));
    let pos: i64 = (4 << 38) | (8 << 12) | 65;
    let mut b = pos.to_be_bytes().to_vec();
    b.push(1);
    e.sim.world_packet(&raw(id::BLOCK_CHANGE, b)).unwrap();
    let t0 = Instant::now();
    e.note_inbound(t0);
    let seen = Cell::new((None, None));
    let look = |e: &mut Engine<Box<dyn Sim>>| {
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            seen.set((
                ctx.target_entity().map(|h| (h.id, h.distance)),
                ctx.target().map(|t| (t.pos, t.face)),
            ));
        });
        e.tick(&mut b, t0);
        seen.get()
    };
    assert_eq!(
        look(&mut e),
        (
            None,
            Some((ghast_protocol::BlockPos::new(4, 65, 8), crate::Face::East))
        )
    );
    e.sim.world_packet(&zombie(50, 6.5)).unwrap();
    let (ent, block) = look(&mut e);
    let (eid, d) = ent.unwrap();
    assert_eq!(eid, 50);
    assert!(
        (d - (8.5 - 6.5 - f64::from(0.6f32 / 2.0))).abs() < 1e-6,
        "{d}"
    );
    assert_eq!(block, None);
    e.sim
        .world_packet(&raw(id::ENTITY_DESTROY, vec![1, 50]))
        .unwrap();
    e.sim.world_packet(&zombie(51, 5.0)).unwrap();
    assert_eq!(look(&mut e), (None, None));
}

/// 1.21.4+ LevelLoadTracker: `player_loaded` waits for the player's column and its eight
/// neighbours (vanilla's first compile of the player's section needs them) and goes out a
/// tick after they are all there, not before.
#[test]
fn player_loaded_waits_for_the_neighbourhood() {
    let mut e = engine(GAME);
    e.handle(Inbound::JoinGame(JoinGame {
        entity_id: 7,
        game_mode: GameMode::Survival,
        dimension: "0".into(),
        hardcore: false,
        dimension_nbt: None,
        respawn_screen: true,
    }));
    e.handle(Inbound::Teleport(Teleport {
        x: 8.5,
        y: 70.0,
        z: 8.5,
        teleport_id: Some(1),
        ..Default::default()
    }));
    e.handle(Inbound::GameState {
        reason: 13,
        value: 0.0,
    });
    load(&mut e, 0, 0);
    let t0 = Instant::now();
    let mut b = Idle;
    let mut loaded_at = None;
    for t in 0..8 {
        if t == 3 {
            for (x, z) in [(-1, -1), (-1, 0), (-1, 1), (0, -1), (0, 1), (1, -1), (1, 0)] {
                load(&mut e, x, z);
            }
        }
        if t == 5 {
            load(&mut e, 1, 1);
        }
        e.note_inbound(t0);
        e.tick(&mut b, t0);
        if std::mem::take(e.outbound()).contains(&Outbound::PlayerLoaded) {
            loaded_at.get_or_insert(t);
        }
    }
    // All nine from tick 5 on: loaded on tick 6.
    assert_eq!(loaded_at, Some(6));
}

/// The engine through the oracle's 26.1 joins (`tests/golden/<version>/joins.jsonl.gz`, the real
/// LevelLoadTracker): every packet of every tick identical (frozen before the gate, position
/// packets answered while loading, gate tick player_loaded → position_look on-ground false →
/// tick_end, the on-ground status packet after it, water, timeout, compiled before the load
/// start, never loaded). The gate's "section compiled" and "timed out" inputs come from the
/// golden (the engine's own signal: the nine columns on two consecutive ticks, tested in
/// `player_loaded_waits_for_the_neighbourhood`).
#[test]
fn joins_match_the_oracle() {
    use serde_json::Value;
    use std::io::BufRead;
    let path = format!(
        "{}/../../tests/golden/{GOLDEN}/joins.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(path).unwrap();
    let lines: Vec<Value> = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    let f64v = |v: &Value| f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    let f32v = |v: &Value| f32::from_bits(u32::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    let v3 = |v: &Value| Vec3::new(f64v(&v[0]), f64v(&v[1]), f64v(&v[2]));
    // Engine packets as the golden names them (others are not in the golden).
    let wire = |o: &Outbound| -> Option<Value> {
        let bits = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        Some(match *o {
            Outbound::TeleportConfirm(id) => serde_json::json!(["teleport_confirm", id]),
            Outbound::TeleportConfirmPose {
                id,
                pos,
                yaw,
                pitch,
            } => serde_json::json!([
                "teleport_confirm",
                id,
                bits(pos),
                yaw.to_bits(),
                pitch.to_bits()
            ]),
            Outbound::PlayerLoaded => serde_json::json!(["player_loaded"]),
            Outbound::ChatSessionUpdate => serde_json::json!(["chat_session_update"]),
            Outbound::TickEnd => serde_json::json!(["tick_end"]),
            Outbound::Move(MovePacket::PositionLook {
                pos,
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "position_look",
                    bits(pos),
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Position {
                pos,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!(["position", bits(pos), on_ground, horizontal_collision])
            }
            Outbound::Move(MovePacket::Look {
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "look",
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Flying {
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!(["flying", on_ground, horizontal_collision])
            }
            _ => return None,
        })
    };
    let golden = |p: &Value| -> Value {
        let b = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
        let og = &p["on_ground"];
        let hc = &p["horizontal_collision"];
        match p["name"].as_str().unwrap() {
            // 26.3: the confirm carries the pose
            "teleport_confirm" if p.get("pos").is_some() => serde_json::json!([
                "teleport_confirm",
                p["teleport_id"],
                b(v3(&p["pos"])),
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits()
            ]),
            "teleport_confirm" => serde_json::json!(["teleport_confirm", p["teleport_id"]]),
            "position_look" => serde_json::json!([
                "position_look",
                b(v3(&p["pos"])),
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "position" => serde_json::json!(["position", b(v3(&p["pos"])), og, hc]),
            "look" => serde_json::json!([
                "look",
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "flying" => serde_json::json!(["flying", og, hc]),
            n => serde_json::json!([n]),
        }
    };
    let water = data::BlockState::parse("water[level=0]").unwrap().id();
    let mut cases = 0;
    let mut i = 0;
    while i < lines.len() {
        let sc = &lines[i];
        assert_eq!(sc["type"], "scenario");
        let name = sc["name"].as_str().unwrap().to_owned();
        let mut ticks = Vec::new();
        i += 1;
        while i < lines.len() && lines[i]["type"] == "tick" {
            ticks.push(&lines[i]);
            i += 1;
        }
        cases += 1;
        let setup = &sc["setup"];
        assert_eq!(setup["game_mode"], "survival", "{name}");
        let health = setup.get("health").map_or(20.0, f32v);
        let mut e = engine(GAME);
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 7,
            game_mode: GameMode::Survival,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        let r = &sc["loaded_chunks"][0];
        let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
        for x in r[0]..=r[2] {
            for z in r[1]..=r[3] {
                load(&mut e, x, z);
            }
        }
        // The stone layer y 63 is the test chunks' own; other fills as block changes.
        for fill in sc["fills"].as_array().unwrap() {
            let v: Vec<i64> = (0..7).map(|k| fill[k].as_i64().unwrap()).collect();
            let state = sc["states"][v[6].to_string()].as_str().unwrap();
            if state == "minecraft:stone" {
                assert_eq!((v[1], v[4]), (63, 63), "{name}");
                continue;
            }
            assert_eq!(state, "minecraft:water[level=0]", "{name}");
            for x in v[0]..=v[3] {
                for y in v[1]..=v[4] {
                    for z in v[2]..=v[5] {
                        let pos = ((x & 0x3FF_FFFF) << 38) | ((z & 0x3FF_FFFF) << 12) | (y & 0xFFF);
                        let mut b = pos.to_be_bytes().to_vec();
                        let mut st = u32::from(water);
                        loop {
                            let byte = (st & 0x7f) as u8;
                            st >>= 7;
                            if st == 0 {
                                b.push(byte);
                                break;
                            }
                            b.push(byte | 0x80);
                        }
                        let raw = RawPacket {
                            id: proto::play::clientbound::id::BLOCK_CHANGE,
                            body: bytes::Bytes::from(b),
                        };
                        e.sim.world_packet(&raw).unwrap();
                    }
                }
            }
        }
        e.handle(Inbound::Health(Health {
            health,
            food: 20,
            saturation: 5.0,
            ..Health::default()
        }));
        e.outbound().clear();
        let mut compiled = false;
        let mut timed_out = false;
        let t0 = Instant::now();
        let mut b = Idle;
        let mut teleport_id = 0;
        for (k, rec) in ticks.iter().enumerate() {
            let want: Vec<Value> = rec["packets"]
                .as_array()
                .unwrap()
                .iter()
                .map(&golden)
                .collect();
            let confirm = rec["packets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["name"] == "teleport_confirm")
                .map(|p| p["teleport_id"].as_i64().unwrap() as i32);
            if k == 0 {
                e.handle(Inbound::Teleport(Teleport {
                    x: f64v(&setup["pos"][0]),
                    y: f64v(&setup["pos"][1]),
                    z: f64v(&setup["pos"][2]),
                    yaw: f32v(&setup["yaw"]),
                    pitch: f32v(&setup["pitch"]),
                    flags: 0,
                    teleport_id: Some(confirm.unwrap_or(teleport_id)),
                    ..Default::default()
                }));
            } else {
                let input = &rec["input"];
                assert_eq!(input["keys"], "", "{name}");
                for ev in input["events"].as_array().into_iter().flatten() {
                    match ev["type"].as_str().unwrap() {
                        "level_chunks_load_start" => e.handle(Inbound::GameState {
                            reason: 13,
                            value: 0.0,
                        }),
                        "section_compiled" => compiled = ev["compiled"].as_bool().unwrap(),
                        "load_timeout" => timed_out = true,
                        "teleport" => {
                            teleport_id += 1;
                            let p = v3(&ev["pos"]);
                            e.handle(Inbound::Teleport(Teleport {
                                x: p.x,
                                y: p.y,
                                z: p.z,
                                yaw: f32v(&ev["yaw"]),
                                pitch: f32v(&ev["pitch"]),
                                flags: 0,
                                teleport_id: Some(confirm.unwrap_or(teleport_id)),
                                ..Default::default()
                            }));
                        }
                        other => panic!("{name}: event {other}"),
                    }
                }
                e.core.test.gate = Some((compiled, timed_out));
                // The oracle's mouse: the input look, from the tick after the gate on.
                if e.core.client_loaded() {
                    e.core
                        .force_look((f32v(&input["yaw"]), f32v(&input["pitch"])));
                }
                e.note_inbound(t0);
                e.tick(&mut b, t0);
            }
            let got: Vec<Value> = std::mem::take(e.outbound())
                .iter()
                .filter_map(&wire)
                .collect();
            assert_eq!(got, want, "{name} tick {k}");
            assert_eq!(
                e.core.client_loaded(),
                rec["client_loaded"].as_bool().unwrap(),
                "{name} tick {k}"
            );
        }
    }
    assert_eq!(cases, 27);
}

/// The entity push switch (`Client::entity_push` / `TickContext::set_entity_push`): with it on
/// (the default) a zombie standing in the player moves it; switched off, from the options or
/// by the behaviour, the player moves exactly as with no zombie at all.
#[test]
fn entity_push_switch() {
    use proto::play::clientbound::id;
    let zombie = |eid: u8, x: f64, z: f64| {
        let mut b = vec![eid];
        b.extend((0x2000u128 + u128::from(eid)).to_be_bytes());
        let ty = data::entity_by_name("zombie").unwrap().id;
        b.extend([(ty & 0x7f) as u8 | 0x80, (ty >> 7) as u8]);
        for v in [x, 64.0, z] {
            b.extend(v.to_be_bytes());
        }
        b.extend([0, 0, 0, 0, 0]);
        RawPacket {
            id: id::SPAWN_ENTITY,
            body: bytes::Bytes::from(b),
        }
    };
    // (option, switch from the behaviour, zombie) -> the feet of 12 ticks, as bits.
    let run = |option: bool, behaviour: Option<bool>, with_zombie: bool| {
        let mut o = opts(GAME);
        o.entity_push = option;
        let sim: Box<dyn Sim> = Box::new(ModernSim::test_overworld());
        let mut e = Engine::new(o, sim);
        join(&mut e);
        e.sim.set_entities(Some(ghast_entity::Config::default()));
        if with_zombie {
            e.sim.world_packet(&zombie(60, 8.7, 8.6)).unwrap();
        }
        let t0 = Instant::now();
        let mut seen = Vec::new();
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            if let Some(on) = behaviour {
                ctx.set_entity_push(on);
                assert_eq!(ctx.entity_push(), on);
            }
        });
        for _ in 0..12 {
            e.note_inbound(t0);
            e.tick(&mut b, t0);
            let p = e.core.pose.pos;
            seen.push([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
        }
        seen
    };
    let alone = run(true, None, false);
    let pushed = run(true, None, true);
    assert_ne!(pushed, alone, "the zombie pushes the player by default");
    assert_eq!(run(true, Some(true), true), pushed);
    assert_eq!(run(false, None, true), alone, "the option off: no push");
    assert_eq!(
        run(true, Some(false), true),
        alone,
        "switched off by the behaviour"
    );
    assert_eq!(run(false, Some(true), true), pushed, "switched back on");
}

/// 26.x `container_click` has no confirm: the ticket `click` returns carries ghast's own action
/// number, and it matches the result the inventory reports on a later tick, both when the click
/// settles (accepted) and when a container packet corrects it (rejected).
#[test]
fn click_tickets_match_their_results() {
    use ghast_inventory::{Click, ClickOutcome, ClickResult, Stack};
    let log = Stack::new(inv::item_id("oak_log").unwrap(), 16, 0);
    // (a container packet after the click) -> (ticket, results seen per tick)
    let run = |correct: bool| {
        let mut e = engine(GAME);
        join(&mut e);
        let mut items = vec![None; 46];
        items[9] = Some(log.clone());
        wire_row::inv_on_window_items(e.inventory_mut(), 0, 1, items, None);
        let t0 = Instant::now();
        let mut ticket = None;
        let mut results: Vec<ClickResult> = Vec::new();
        for tick in 0..12 {
            if correct && tick == 3 {
                // the server disagreed: it resends the slot
                e.inventory_mut()
                    .on_set_slot_modern(0, 2, 9, Some(log.clone()));
            }
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                results.extend(ctx.events().inventory.clicks.iter().copied());
                if tick == 0 {
                    ctx.open_inventory().expect("inventory refused");
                } else if ticket.is_none() {
                    ticket = Some(
                        ctx.click(Click::Swap { slot: 9, hotbar: 0 })
                            .expect("click refused"),
                    );
                }
            });
            e.note_inbound(t0);
            e.tick(&mut b, t0);
        }
        (ticket.unwrap(), results)
    };
    for (correct, want) in [
        (false, ClickOutcome::Accepted),
        (true, ClickOutcome::Rejected),
    ] {
        let (ticket, results) = run(correct);
        assert_eq!(ticket.window_id, 0, "{ticket:?}");
        assert_eq!(results.len(), 1, "{ticket:?} {results:?}");
        assert!(ticket.matches(&results[0]), "{ticket:?} vs {results:?}");
        assert_eq!(results[0].outcome, want);
    }
}

/// 26.x `update_time`: the game time and the world clocks (`ClientClockManager`); the day is
/// the dimension's `default_clock` (the overworld clock here, by its registry id), counted on
/// at its rate between updates, partial ticks included; a paused clock has rate 0.
#[test]
fn world_time_follows_the_day_clock() {
    use proto::play::clientbound as cb;
    let mut e = engine(GAME);
    join(&mut e);
    {
        use proto::configuration::clientbound as cc;
        let reg = cc::RegistryData {
            id: "minecraft:world_clock".into(),
            entries: ["minecraft:overworld", "minecraft:the_end"]
                .iter()
                .map(|k| cc::RegistryDataEntries {
                    key: (*k).into(),
                    value: None,
                })
                .collect(),
        };
        e.sim.registry_data(&RawPacket::from_packet(&reg).unwrap());
    }
    let clock = |id, total_ticks, partial_tick, rate| cb::UpdateTimeClockUpdates {
        id,
        total_ticks,
        partial_tick,
        rate,
    };
    let feed =
        |e: &mut Engine<Box<dyn Sim>>, age, clocks: Vec<cb::UpdateTimeClockUpdates>, ticks| {
            let raw = RawPacket::from_packet(&cb::UpdateTime {
                age,
                clock_updates: clocks,
            })
            .unwrap();
            let mut wire = Wire::default();
            let inbound = <Marker as crate::version::ClientVersion>::decode_play(&raw, &mut wire)
                .unwrap()
                .expect("update_time decoded");
            e.handle(inbound);
            let t0 = Instant::now();
            for _ in 0..ticks {
                e.note_inbound(t0);
                e.tick(&mut Idle, t0);
            }
            e.core.time.world_time().unwrap()
        };
    // the end clock (id 1) is listed first: the day is still the overworld's (id 0)
    let t = feed(
        &mut e,
        24_000,
        vec![clock(1, 77, 0.0, 1.0), clock(0, 48_000 + 13_000, 0.0, 1.0)],
        4,
    );
    assert_eq!((t.age, t.day_time, t.day_rate), (24_004, Some(61_004), 1.0));
    assert_eq!((t.time_of_day(), t.day()), (Some(13_004), Some(2)));
    // a partial update (only the overworld clock) at half rate: whole ticks once the
    // fraction carries over
    let t = feed(&mut e, 24_010, vec![clock(0, 100, 0.25, 0.5)], 1);
    assert_eq!((t.age, t.day_time), (24_011, Some(100)));
    let t = feed(&mut e, 24_011, vec![], 1);
    assert_eq!((t.age, t.day_time), (24_012, Some(101)));
    // paused (`advance_time` off): rate 0
    let t = feed(&mut e, 24_100, vec![clock(0, 500, 0.0, 0.0)], 10);
    assert_eq!((t.age, t.day_time), (24_110, Some(500)));
    assert!(t.day_frozen());
}

/// Dead (the death screen): no place, dig, attack, button or click is written, so nothing is
/// predicted that the server — which drops `use_item_on` without an ack from its respawn
/// until `player_loaded` — would never answer. After the respawn the first placement follows
/// the new `player_loaded`.
#[test]
fn no_actions_while_dead_or_before_player_loaded() {
    use ghast_inventory::{Click, Stack};
    let mut e = engine(GAME);
    join(&mut e);
    let support = ghast_protocol::BlockPos::new(8, 63, 10);
    let target = ghast_protocol::BlockPos::new(8, 64, 10);
    let stone = inv::item_id("stone").unwrap();
    e.inventory_mut()
        .on_set_slot(0, 36, Some(Stack::new(stone, 16, 0)));
    let t0 = Instant::now();
    let hit = Vec3::new(8.5, 64.0, 10.5);
    // Aim at the support first.
    for _ in 0..20 {
        e.note_inbound(t0);
        e.tick(
            &mut Script(|ctx: &mut TickContext<'_>| ctx.set_aim(0.0, 39.0)),
            t0,
        );
        e.outbound().clear();
    }
    e.handle(Inbound::Health(crate::common::Health {
        health: 0.0,
        food: 20,
        saturation: 0.0,
        ..crate::common::Health::default()
    }));
    let mut refused = Vec::new();
    for _ in 0..5 {
        e.note_inbound(t0);
        e.tick(
            &mut Script(|ctx: &mut TickContext<'_>| {
                ctx.set_buttons(crate::hands::Buttons {
                    left: true,
                    right: true,
                });
                refused.push((
                    ctx.place(support, crate::common::Face::Up, hit),
                    ctx.dig(support, crate::common::Face::Up),
                    ctx.click(Click::Pickup {
                        slot: 36,
                        right: false,
                    }),
                ));
            }),
            t0,
        );
        let out = std::mem::take(e.outbound());
        assert!(
            !out.iter().any(|o| matches!(
                o,
                Outbound::Place { .. }
                    | Outbound::PlaceInside { .. }
                    | Outbound::Dig { .. }
                    | Outbound::Inventory(_)
            )),
            "{out:?}"
        );
    }
    assert!(
        refused
            .iter()
            .all(|r| *r == (false, false, Err(ClickRefused::Dead))),
        "{refused:?}"
    );
    assert_eq!(e.sim.raw_block(target.x, target.y, target.z), Some(0));
    // Respawn in the same dimension: actions wait for the level gate, then place again.
    e.handle(Inbound::Respawn {
        dimension: "0".into(),
        game_mode: GameMode::Survival,
        keep: 0,
    });
    e.handle(Inbound::Teleport(Teleport {
        x: 8.5,
        y: 64.0,
        z: 8.5,
        teleport_id: Some(2),
        ..Default::default()
    }));
    e.handle(Inbound::GameState {
        reason: 13,
        value: 0.0,
    });
    e.handle(Inbound::Health(crate::common::Health {
        health: 20.0,
        food: 20,
        saturation: 5.0,
        ..crate::common::Health::default()
    }));
    let mut sent = Vec::new();
    for _ in 0..40 {
        e.note_inbound(t0);
        e.tick(
            &mut Script(|ctx: &mut TickContext<'_>| {
                ctx.set_aim(0.0, 39.0);
                let _ = ctx.place(support, crate::common::Face::Up, hit);
            }),
            t0,
        );
        sent.extend(std::mem::take(e.outbound()));
    }
    let loaded = sent
        .iter()
        .position(|o| *o == Outbound::PlayerLoaded)
        .expect("player_loaded");
    let first_place = sent
        .iter()
        .position(|o| matches!(o, Outbound::Place { .. } | Outbound::PlaceInside { .. }))
        .expect("a placement after the respawn");
    assert!(loaded < first_place, "{sent:?}");
}

/// The piston goldens through the engine: block events, block updates and set-time packets as
/// wire packets, the client's moving blocks ticked after the entities; every tick the movement
/// packets, the watched region's blocks and (with tracking) the other entities' positions are
/// compared with the oracle. A case ends at the first tick the engine flags
/// (`piston_uncertain`). Returns (cases, ticks, cases ended by a flag).
pub(super) fn pistons_replay(path: &std::path::Path, tracking: bool) -> (usize, usize, usize) {
    use golden::{ext_of, player_of};
    use proto::play::clientbound as cb;
    use serde_json::Value;
    use std::io::BufRead;
    let f64v = |v: &Value| f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    let f32v = |v: &Value| f32::from_bits(u32::from_str_radix(v[1].as_str().unwrap(), 16).unwrap());
    fn body<P: ghast_protocol::Packet + ghast_protocol::Encode>(p: &P) -> bytes::Bytes {
        let mut enc = ghast_protocol::FrameEncoder::new();
        enc.write_packet(p).unwrap();
        let out = enc.out_mut().split().freeze();
        let mut r = &out[..];
        for _ in 0..2 {
            while r[0] & 0x80 != 0 {
                r = &r[1..];
            }
            r = &r[1..];
        }
        bytes::Bytes::copy_from_slice(r)
    }
    let v3 = |v: &Value| [f64v(&v[0]), f64v(&v[1]), f64v(&v[2])];
    let bits = |p: [f64; 3]| [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
    let ours = |o: &Outbound| -> Option<Value> {
        Some(match *o {
            Outbound::Move(MovePacket::Position {
                pos,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "position",
                    bits([pos.x, pos.y, pos.z]),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::PositionLook {
                pos,
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "position_look",
                    bits([pos.x, pos.y, pos.z]),
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Look {
                yaw,
                pitch,
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!([
                    "look",
                    yaw.to_bits(),
                    pitch.to_bits(),
                    on_ground,
                    horizontal_collision
                ])
            }
            Outbound::Move(MovePacket::Flying {
                on_ground,
                horizontal_collision,
            }) => {
                serde_json::json!(["flying", on_ground, horizontal_collision])
            }
            Outbound::EntityAction { action, .. } => serde_json::json!([
                "entity_action",
                match action {
                    EntityAction::StartSprinting => "start_sprinting",
                    EntityAction::StopSprinting => "stop_sprinting",
                    _ => "other",
                }
            ]),
            _ => return None,
        })
    };
    let theirs = |p: &Value| -> Option<Value> {
        let (og, hc) = (&p["on_ground"], &p["horizontal_collision"]);
        Some(match p["name"].as_str().unwrap() {
            "position" => serde_json::json!(["position", bits(v3(&p["pos"])), og, hc]),
            "position_look" => serde_json::json!([
                "position_look",
                bits(v3(&p["pos"])),
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "look" => serde_json::json!([
                "look",
                f32v(&p["yaw"]).to_bits(),
                f32v(&p["pitch"]).to_bits(),
                og,
                hc
            ]),
            "flying" => serde_json::json!(["flying", og, hc]),
            "entity_action" => serde_json::json!(["entity_action", p["action_name"]]),
            _ => return None,
        })
    };
    struct Keys(Controls);
    impl Behavior for Keys {
        fn name(&self) -> &str {
            "pistons-replay"
        }
        fn tick(&mut self, ctx: &mut TickContext<'_>) {
            ctx.set_controls(self.0);
        }
    }
    let block_change = |e: &mut Engine<Box<dyn Sim>>, x: i64, y: i64, z: i64, id: u32| {
        let pos = ((x & 0x3FF_FFFF) << 38) | ((z & 0x3FF_FFFF) << 12) | (y & 0xFFF);
        let mut b = pos.to_be_bytes().to_vec();
        let mut st = id;
        loop {
            let byte = (st & 0x7f) as u8;
            st >>= 7;
            if st == 0 {
                b.push(byte);
                break;
            }
            b.push(byte | 0x80);
        }
        e.sim
            .world_packet(&RawPacket {
                id: cb::id::BLOCK_CHANGE,
                body: bytes::Bytes::from(b),
            })
            .unwrap();
    };
    let spawn = |e: &mut Engine<Box<dyn Sim>>, ev: &Value| {
        let ty = data::entity_by_name(ev["entity"].as_str().unwrap())
            .unwrap()
            .id;
        let [x, y, z] = v3(&ev["pos"]);
        let id = ev["id"].as_i64().unwrap() as i32;
        let raw = RawPacket {
            id: cb::id::SPAWN_ENTITY,
            body: body(&cb::SpawnEntity {
                entity_id: id,
                // The oracle's UUID (`Ext.spawn`): its string is the scoreboard name teams use.
                object_uuid: uuid::Uuid::from_u64_pair(0x65_6e74, id as u64),
                r#type: i32::from(ty),
                x,
                y,
                z,
                velocity: ghast_protocol::types::LpVec3::ZERO,
                pitch: 0,
                yaw: (f32v(&ev["yaw"]) * 256.0 / 360.0).floor() as i32 as i8,
                head_pitch: 0,
                object_data: 0,
            }),
        };
        e.sim.world_packet(&raw).unwrap();
    };
    let reader = std::io::BufReader::new(flate2::read::GzDecoder::new(
        std::fs::File::open(path).unwrap(),
    ));
    let mut lines = reader
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .peekable();
    let (mut cases, mut ticks_done, mut flagged) = (0, 0, 0);
    let mut failed = Vec::new();
    while let Some(sc) = lines.next() {
        let name = sc["name"].as_str().unwrap().to_owned();
        let mut ticks = Vec::new();
        while lines.peek().is_some_and(|l| l["type"] == "tick") {
            ticks.push(lines.next().unwrap());
        }
        // Without the tracker only cases without other entities.
        if !tracking && sc["setup"]["ext"]["entities"].is_array() {
            continue;
        }
        cases += 1;
        let setup = &sc["setup"];
        let mut o = opts(GAME);
        o.inventory = INVENTORY;
        let mut e: Engine<Box<dyn Sim>> = Engine::new(o, Box::new(ModernSim::test_overworld()));
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 7,
            game_mode: match setup["game_mode"].as_str().unwrap() {
                "spectator" => GameMode::Spectator,
                "creative" => GameMode::Creative,
                "adventure" => GameMode::Adventure,
                _ => GameMode::Survival,
            },
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        e.sim.test_set_own_id(7);
        e.sim.set_entities(tracking.then(|| {
            ghast_entity::Config::default()
                .with_metadata(true)
                .with_equipment(false)
                .with_effects(false)
                .with_events(false)
        }));
        let (cx, cz) = (
            (f64v(&setup["pos"][0]).floor() as i32) >> 4,
            (f64v(&setup["pos"][2]).floor() as i32) >> 4,
        );
        e.sim
            .world_packet(&RawPacket {
                id: cb::id::UPDATE_VIEW_POSITION,
                body: body(&cb::UpdateViewPosition {
                    chunk_x: cx,
                    chunk_z: cz,
                }),
            })
            .unwrap();
        for r in sc["loaded_chunks"].as_array().unwrap() {
            let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
            for x in r[0]..=r[2] {
                for z in r[1]..=r[3] {
                    e.sim.world_packet(&chunk(x, z)).unwrap();
                }
            }
            for x in r[0] * 16..r[2] * 16 + 16 {
                for z in r[1] * 16..r[3] * 16 + 16 {
                    e.sim.predict_air(x, 63, z);
                }
            }
        }
        for fill in sc["fills"].as_array().unwrap() {
            let v: Vec<i64> = (0..7).map(|k| fill[k].as_i64().unwrap()).collect();
            for x in v[0]..=v[3] {
                for y in v[1]..=v[4] {
                    for z in v[2]..=v[5] {
                        block_change(&mut e, x, y, z, v[6] as u32);
                    }
                }
            }
        }
        e.handle(Inbound::Teleport(Teleport {
            x: f64v(&setup["pos"][0]),
            y: f64v(&setup["pos"][1]),
            z: f64v(&setup["pos"][2]),
            yaw: f32v(&setup["yaw"]),
            pitch: f32v(&setup["pitch"]),
            teleport_id: None,
            ..Default::default()
        }));
        let p = player_of(&sc, &ticks[0]);
        e.sim.test_set_modern(p, ext_of(&sc, &ticks[0]));
        for ev in setup["ext"]["entities"].as_array().into_iter().flatten() {
            spawn(&mut e, ev);
        }
        e.core.pose.pos = Vec3::new(p.pos[0], p.pos[1], p.pos[2]);
        e.core.pose.yaw = p.yaw;
        e.core.pose.pitch = p.pitch;
        e.core.level.started = true;
        e.core.test_set_loaded();
        e.core.ready = true;
        e.outbound().clear();
        let watch: Vec<i32> = setup["ext"]["pistons"]["watch"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap() as i32)
            .collect();
        let snap = |e: &Engine<Box<dyn Sim>>| {
            let mut v = Vec::new();
            for x in watch[0]..=watch[3] {
                for y in watch[1]..=watch[4] {
                    for z in watch[2]..=watch[5] {
                        v.push(e.sim.raw_block(x, y, z).unwrap_or(u32::MAX));
                    }
                }
            }
            v
        };
        let mut before = snap(&e);
        let t0 = Instant::now();
        for (k, rec) in ticks.iter().enumerate().skip(1) {
            let input = &rec["input"];
            for ev in input["events"].as_array().into_iter().flatten() {
                match ev["type"].as_str().unwrap() {
                    "block_action" => {
                        let q = &ev["pos"];
                        let raw = RawPacket {
                            id: cb::id::BLOCK_ACTION,
                            body: body(&cb::BlockAction {
                                location: ghast_protocol::BlockPos::new(
                                    q[0].as_i64().unwrap() as i32,
                                    q[1].as_i64().unwrap() as i32,
                                    q[2].as_i64().unwrap() as i32,
                                ),
                                byte1: ev["action"].as_u64().unwrap() as u8,
                                byte2: ev["data"].as_u64().unwrap() as u8,
                                block_id: ev["block"].as_i64().unwrap() as i32,
                            }),
                        };
                        e.sim.world_packet(&raw).unwrap();
                    }
                    "block_change" => {
                        let q = &ev["pos"];
                        block_change(
                            &mut e,
                            q[0].as_i64().unwrap(),
                            q[1].as_i64().unwrap(),
                            q[2].as_i64().unwrap(),
                            ev["raw"].as_u64().unwrap() as u32,
                        );
                    }
                    "world_time" => {
                        let raw = RawPacket::from_packet(&cb::UpdateTime {
                            age: ev["time"].as_i64().unwrap(),
                            clock_updates: vec![],
                        })
                        .unwrap();
                        e.sim.world_packet(&raw).unwrap();
                    }
                    "spawn" => spawn(&mut e, ev),
                    "ride" => {
                        // The oracle's player is entity 1, ours 7.
                        let passengers = ev["passengers"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| match v.as_i64().unwrap() as i32 {
                                1 => 7,
                                x => x,
                            })
                            .collect();
                        let raw = RawPacket {
                            id: cb::id::SET_PASSENGERS,
                            body: body(&cb::SetPassengers {
                                entity_id: ev["vehicle"].as_i64().unwrap() as i32,
                                passengers,
                            }),
                        };
                        e.sim.world_packet(&raw).unwrap();
                    }
                    "entity_equipment" => {
                        // A saddle (slot 7): entity id, slot, count 1, item, no component changes.
                        assert_eq!(ev["slot"].as_str(), Some("saddle"), "{name}");
                        let id = ev["id"].as_i64().unwrap() as u8;
                        let item = inv::item_id(ev["item"].as_str().unwrap()).unwrap();
                        assert!(id < 0x80 && item < 0x4000);
                        let mut b = vec![id, 7, 1];
                        if item < 0x80 {
                            b.push(item as u8);
                        } else {
                            b.extend([(item & 0x7f) as u8 | 0x80, (item >> 7) as u8]);
                        }
                        b.extend([0, 0]);
                        e.sim
                            .world_packet(&RawPacket {
                                id: cb::id::ENTITY_EQUIPMENT,
                                body: bytes::Bytes::from(b),
                            })
                            .unwrap();
                    }
                    other => panic!("{name}: event {other}"),
                }
            }
            let keys = input["keys"].as_str().unwrap();
            let has = |k: &str| keys.split(',').any(|n| n == k);
            let mut b = Keys(Controls {
                forward: has("forward"),
                back: has("back"),
                left: has("left"),
                right: has("right"),
                jump: has("jump"),
                sneak: has("sneak"),
                sprint: has("sprint"),
            });
            e.core
                .force_look((f32v(&input["yaw"]), f32v(&input["pitch"])));
            e.note_inbound(t0);
            e.tick(&mut b, t0);
            if e.sim.piston_uncertain() {
                flagged += 1;
                break;
            }
            let out = std::mem::take(e.outbound());
            let got: Vec<Value> = out.iter().filter_map(&ours).collect();
            let want: Vec<Value> = rec["packets"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(&theirs)
                .collect();
            if got != want {
                failed.push(format!("{name} tick {k}: got {got:?} want {want:?}"));
                break;
            }
            // The vehicle the client moves itself (a lid's push included).
            if let (Some(v), Some(want)) = (e.sim.vehicle(), rec.get("vehicle"))
                && v.controlled
            {
                let got = bits([v.pos.x, v.pos.y, v.pos.z]);
                let want = bits(v3(&want["pos"]));
                if got != want {
                    failed.push(format!("{name} tick {k}: vehicle at {got:?} want {want:?}"));
                    break;
                }
            }
            // The watched blocks the tick changed.
            let now = snap(&e);
            let mut changes = Vec::new();
            let mut i = 0;
            for x in watch[0]..=watch[3] {
                for y in watch[1]..=watch[4] {
                    for z in watch[2]..=watch[5] {
                        if now[i] != before[i] {
                            changes.push(serde_json::json!([x, y, z, now[i]]));
                        }
                        i += 1;
                    }
                }
            }
            before = now;
            if Value::Array(changes.clone()) != rec["pistons"]["changes"] {
                failed.push(format!(
                    "{name} tick {k}: blocks {changes:?} want {}",
                    rec["pistons"]["changes"]
                ));
                break;
            }
            // The other entities where the moving blocks left them.
            if let (true, Some(ents), Some(t)) =
                (tracking, rec["entities"].as_array(), e.sim.entities())
            {
                let mut bad = None;
                for en in ents
                    .iter()
                    .filter(|en| en.get("player").is_none() && en.get("pos").is_some())
                {
                    let id = en["id"].as_i64().unwrap() as i32;
                    let want = bits(v3(&en["pos"]));
                    let got = t.get(id).map(|x| bits(x.position()));
                    if got != Some(want) {
                        bad = Some(format!(
                            "{name} tick {k}: entity {id} at {got:?} want {want:?}"
                        ));
                        break;
                    }
                }
                if let Some(b) = bad {
                    failed.push(b);
                    break;
                }
            }
            ticks_done += 1;
        }
    }
    eprintln!(
        "{} through the engine (tracking {tracking}): {cases} cases, {ticks_done} ticks, {flagged} ended by piston_uncertain",
        path.display()
    );
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    (cases, ticks_done, flagged)
}

/// The piston golden (`pistons.jsonl.gz`) through the engine, without and with entity tracking.
#[test]
fn pistons_match_the_oracle() {
    let path = std::path::PathBuf::from(format!(
        "{}/../../tests/golden/{GOLDEN}/pistons.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    ));
    pistons_replay(&path, false);
    pistons_replay(&path, true);
}

/// The shulker box golden (`shulker_boxes.jsonl.gz`) through the engine: the block events reach
/// the client's lids through the block-action path; the open lids collide and push.
#[test]
fn shulker_boxes_match_the_oracle() {
    let path = std::path::PathBuf::from(format!(
        "{}/../../tests/golden/{GOLDEN}/shulker_boxes.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    ));
    if !path.exists() {
        return;
    }
    let (cases, ticks, flagged) = pistons_replay(&path, false);
    assert!(
        cases >= 94 && ticks > 3500 && flagged == 0,
        "{cases} cases, {ticks} ticks, {flagged} flagged"
    );
}

/// The cached piston fuzz (`oracle/cache/<version>/fuzz-pistons/`, git-ignored) through the
/// engine with entity tracking.
#[test]
#[ignore = "cache run: cargo test --release -p ghast-client --lib -- --ignored pistons_cache"]
fn pistons_cache() {
    let dir = std::env::var_os("PISTON_CACHE").map_or_else(
        || {
            std::path::PathBuf::from(format!(
                "{}/../../oracle/cache/{GOLDEN}/fuzz-pistons",
                env!("CARGO_MANIFEST_DIR")
            ))
        },
        std::path::PathBuf::from,
    );
    let Ok(rd) = std::fs::read_dir(&dir) else {
        eprintln!("skipped: {} not found", dir.display());
        return;
    };
    let mut files: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    files.sort();
    let (mut c, mut t, mut f) = (0, 0, 0);
    for p in &files {
        let (a, b, d) = pistons_replay(p, true);
        c += a;
        t += b;
        f += d;
    }
    eprintln!(
        "{GOLDEN} piston cache through the engine: {c} cases, {t} ticks, {f} ended by a flag"
    );
}

/// A `remove_resource_pack` before any offer is a no-op (vanilla's `popPack` / `popAll` on an
/// empty manager): no pack manager is allocated, no event, nothing sent.
#[test]
fn a_pack_removal_without_packs_does_nothing() {
    let mut e = engine(GAME);
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    let mut b = Idle;
    e.tick(&mut b, t0);
    e.outbound().clear();
    e.handle(Inbound::ResourcePackPop(None));
    e.handle(Inbound::ResourcePackPop(Some(uuid::Uuid::from_u128(7))));
    assert!(e.core.packs.is_none());
    assert!(e.core.pending.resource_packs().is_empty());
    assert!(e.outbound().is_empty());
}
