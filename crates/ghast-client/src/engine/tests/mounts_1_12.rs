//! The engine replay of the 1.12.2 living mount goldens (`tests/golden/1.12.2/mounts.jsonl.gz`):
//! the horse, llama or pig arrives as a real 1.12.2 spawn-mob packet (with its entity data) and
//! entity-properties packet (movement speed, jump strength) through the sim's tracker, the player
//! boards it by `set_passengers`, holds a carrot on a stick through its inventory, and the
//! server's moves, corrections and entity data of the mount are real 1.12.2 packets. Every
//! packet of every tick (`look`, `steer_vehicle`, `vehicle_move`, the riding jump with its jump
//! boost, the movement packets after a dismount) must equal vanilla's.

use super::tests::opts;
use super::*;
use crate::common::{EntityAction, JoinGame};
use crate::phys_golden::v112 as golden;
use crate::sim::Sim12;
use ghast_protocol::RawPacket;
use ghast_protocol::v1_12_2::play::clientbound as cb;
use serde_json::Value;
use std::io::BufRead;

/// A packet body under construction (1.12.2 wire types).
#[derive(Default)]
struct Body(Vec<u8>);

impl Body {
    fn varint(mut self, v: i32) -> Self {
        let mut u = v as u32;
        loop {
            if u & !0x7F == 0 {
                self.0.push(u as u8);
                return self;
            }
            self.0.push((u as u8 & 0x7F) | 0x80);
            u >>= 7;
        }
    }
    fn uuid(mut self, most: u64, least: u64) -> Self {
        self.0.extend_from_slice(&most.to_be_bytes());
        self.0.extend_from_slice(&least.to_be_bytes());
        self
    }
    fn f64(mut self, v: f64) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn i8(mut self, v: i8) -> Self {
        self.0.push(v as u8);
        self
    }
    fn i16(mut self, v: i16) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn i32(mut self, v: i32) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bool(mut self, v: bool) -> Self {
        self.0.push(u8::from(v));
        self
    }
    fn f32(mut self, v: f32) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn string(self, s: &str) -> Self {
        let mut b = self.varint(s.len() as i32);
        b.0.extend_from_slice(s.as_bytes());
        b
    }
    fn raw(self, id: i32) -> RawPacket {
        RawPacket {
            id,
            body: bytes::Bytes::from(self.0),
        }
    }
}

fn f64v(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap())
}

fn f32v(v: &Value) -> f32 {
    f32::from_bits(u32::from_str_radix(v[1].as_str().unwrap(), 16).unwrap())
}

/// The angle byte of a move packet (`floor(a * 256 / 360)`).
fn angle(yaw: f32) -> i8 {
    (yaw * 256.0 / 360.0).floor() as i32 as i8
}

/// The packets of a mount spawn (`Mounts.Mount`): the spawn-mob packet with the mount's entity
/// data (the horse status byte; the pig's saddle and boost time) and the entity properties.
fn mount_packets(ev: &Value, vel: [i16; 3]) -> Vec<RawPacket> {
    let eid = ev["id"].as_i64().unwrap() as i32;
    let ty = ev["entity"].as_str().unwrap();
    let mob = ghast_data::v1_12::entity_by_name(ty)
        .unwrap_or_else(|| panic!("entity {ty}"))
        .id;
    // `(byte) (yaw * 256 / 360)` of the spawn-mob packet (a cast, not a floor).
    let yaw = (f32v(&ev["yaw"]) * 256.0 / 360.0) as i32 as i8;
    let p = &ev["pos"];
    let mut b = Body::default()
        .varint(eid)
        .uuid(0x0065_6e74, eid as u64)
        .varint(i32::from(mob))
        .f64(f64v(&p[0]))
        .f64(f64v(&p[1]))
        .f64(f64v(&p[2]))
        .i8(yaw)
        .i8(0)
        .i8(yaw)
        .i16(vel[0])
        .i16(vel[1])
        .i16(vel[2]);
    let pig = ty == "pig";
    // Every spawn carries the whole entity data; the baby flag (12) sizes a llama.
    b = b.i8(12).varint(6).bool(false);
    if pig {
        b = b
            .i8(13)
            .varint(6)
            .bool(ev["saddle"].as_bool().unwrap())
            .i8(14)
            .varint(1)
            .varint(0);
    } else {
        b = b.i8(13).varint(0).i8(ev["flags"].as_i64().unwrap() as i8);
    }
    let spawn = b.i8(-1).raw(cb::id::SPAWN_ENTITY_LIVING);
    let mut attrs = Body::default()
        .varint(eid)
        .i32(if pig { 1 } else { 2 })
        .string("generic.movementSpeed")
        .f64(f64v(&ev["speed"]))
        .varint(0);
    if !pig {
        attrs = attrs
            .string("horse.jumpStrength")
            .f64(f64v(&ev["jump"]))
            .varint(0);
    }
    vec![spawn, attrs.raw(cb::id::ENTITY_UPDATE_ATTRIBUTES)]
}

/// The 1.12.2 packet of one oracle event (see `oracle/src/mc_1_12_2/.../Mounts.java`, `Ent.java`).
fn packet(ev: &Value) -> RawPacket {
    let id = |k: &str| ev[k].as_i64().unwrap() as i32;
    let pos = |b: Body| {
        let p = &ev["pos"];
        b.f64(f64v(&p[0])).f64(f64v(&p[1])).f64(f64v(&p[2]))
    };
    match ev["type"].as_str().unwrap() {
        "spawn" => {
            let eid = id("id");
            let yaw = angle(f32v(&ev["yaw"]));
            let ty = ev["entity"].as_str().unwrap();
            let object = match ty {
                "boat" => Some(1),
                "item" => Some(2),
                _ => None,
            };
            if let Some(object) = object {
                let b = Body::default()
                    .varint(eid)
                    .uuid(0x0065_6e74, eid as u64)
                    .i8(object);
                pos(b)
                    .i8(0)
                    .i8(yaw)
                    .i32(0)
                    .i16(0)
                    .i16(0)
                    .i16(0)
                    .raw(cb::id::SPAWN_ENTITY)
            } else {
                let mob = ghast_data::v1_12::entity_by_name(ty)
                    .unwrap_or_else(|| panic!("entity {ty}"))
                    .id;
                let b = Body::default()
                    .varint(eid)
                    .uuid(0x0065_6e74, eid as u64)
                    .varint(i32::from(mob));
                pos(b)
                    .i8(yaw)
                    .i8(0)
                    .i8(yaw)
                    .i16(0)
                    .i16(0)
                    .i16(0)
                    .i8(-1)
                    .raw(cb::id::SPAWN_ENTITY_LIVING)
            }
        }
        "entity_move" => {
            let b = Body::default().varint(id("id"));
            pos(b)
                .i8(angle(f32v(&ev["yaw"])))
                .i8(0)
                .bool(ev["on_ground"].as_bool().unwrap())
                .raw(cb::id::ENTITY_TELEPORT)
        }
        "entity_rel_move" => Body::default()
            .varint(id("id"))
            .i16(id("dx") as i16)
            .i16(id("dy") as i16)
            .i16(id("dz") as i16)
            .bool(ev["on_ground"].as_bool().unwrap())
            .raw(cb::id::REL_ENTITY_MOVE),
        "ride" => {
            let ps = ev["passengers"].as_array().unwrap();
            let mut b = Body::default()
                .varint(id("vehicle"))
                .varint(ps.len() as i32);
            for v in ps {
                b = b.varint(v.as_i64().unwrap() as i32);
            }
            b.raw(cb::id::SET_PASSENGERS)
        }
        "vehicle_move" => pos(Body::default())
            .f32(f32v(&ev["yaw"]))
            .f32(f32v(&ev["pitch"]))
            .raw(cb::id::VEHICLE_MOVE),
        "horse_flags" => Body::default()
            .varint(id("id"))
            .i8(13)
            .varint(0)
            .i8(id("flags") as i8)
            .i8(-1)
            .raw(cb::id::ENTITY_METADATA),
        "pig_boost" => Body::default()
            .varint(id("id"))
            .i8(14)
            .varint(1)
            .varint(id("time"))
            .i8(-1)
            .raw(cb::id::ENTITY_METADATA),
        "mount_velocity" => Body::default()
            .varint(id("id"))
            .i16(id("x") as i16)
            .i16(id("y") as i16)
            .i16(id("z") as i16)
            .raw(cb::id::ENTITY_VELOCITY),
        "mount_head" => Body::default()
            .varint(id("id"))
            .i8(angle(f32v(&ev["yaw"])))
            .raw(cb::id::ENTITY_HEAD_ROTATION),
        "mount_move_look" => Body::default()
            .varint(id("id"))
            .i16(id("dx") as i16)
            .i16(id("dy") as i16)
            .i16(id("dz") as i16)
            .i8(angle(f32v(&ev["yaw"])))
            .i8(0)
            .bool(ev["on_ground"].as_bool().unwrap())
            .raw(cb::id::ENTITY_MOVE_LOOK),
        "mount_look" => Body::default()
            .varint(id("id"))
            .i8(angle(f32v(&ev["yaw"])))
            .i8(0)
            .bool(ev["on_ground"].as_bool().unwrap())
            .raw(cb::id::ENTITY_LOOK),
        other => panic!("event {other}"),
    }
}

fn login_packet() -> RawPacket {
    Body::default()
        .i32(1)
        .i8(0)
        .i32(0)
        .i8(1)
        .i8(20)
        .string("flat")
        .bool(false)
        .raw(cb::id::LOGIN)
}

/// An `equip` event: the hand's stack in the inventory window (main hand = hotbar slot 0,
/// window slot 36; off hand = window slot 45).
fn equip(e: &mut Engine<Sim12>, ev: &Value) {
    let slot = match ev["slot"].as_str().unwrap() {
        "mainhand" => 36,
        "offhand" => 45,
        other => panic!("slot {other}"),
    };
    let stack = match ev.get("item").and_then(Value::as_str) {
        Some("carrot_on_a_stick") => Some(ghast_inventory::Stack::new(398, 1, 0)),
        None => None,
        Some(other) => panic!("item {other}"),
    };
    e.inventory_mut().on_set_slot(0, slot, stack);
}

/// The packets of a tick, as comparable values.
fn ours(o: &Outbound) -> Option<Value> {
    let bits = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    Some(match *o {
        Outbound::Move(MovePacket::Position { pos, on_ground, .. }) => {
            serde_json::json!(["position", bits(pos), on_ground])
        }
        Outbound::Move(MovePacket::PositionLook {
            pos,
            yaw,
            pitch,
            on_ground,
            ..
        }) => serde_json::json!([
            "position_look",
            bits(pos),
            yaw.to_bits(),
            pitch.to_bits(),
            on_ground
        ]),
        Outbound::Move(MovePacket::Look {
            yaw,
            pitch,
            on_ground,
            ..
        }) => serde_json::json!(["look", yaw.to_bits(), pitch.to_bits(), on_ground]),
        Outbound::Move(MovePacket::Flying { on_ground, .. }) => {
            serde_json::json!(["flying", on_ground])
        }
        Outbound::VehicleMove {
            pos, yaw, pitch, ..
        } => serde_json::json!(["vehicle_move", bits(pos), yaw.to_bits(), pitch.to_bits()]),
        Outbound::SteerVehicle {
            sideways,
            forward,
            jump,
            sneak,
        } => serde_json::json!([
            "steer_vehicle",
            sideways.to_bits(),
            forward.to_bits(),
            jump,
            sneak
        ]),
        Outbound::RidingJump { strength, .. } => {
            serde_json::json!(["entity_action", "start_riding_jump", strength])
        }
        Outbound::EntityAction { action, .. } => match action {
            EntityAction::StartSprinting => serde_json::json!(["entity_action", "start_sprinting"]),
            EntityAction::StopSprinting => serde_json::json!(["entity_action", "stop_sprinting"]),
            EntityAction::StartSneaking => serde_json::json!(["entity_action", "start_sneaking"]),
            EntityAction::StopSneaking => serde_json::json!(["entity_action", "stop_sneaking"]),
            _ => serde_json::json!(["entity_action", "other"]),
        },
        Outbound::Abilities { .. } => serde_json::json!(["abilities"]),
        _ => return None,
    })
}

fn theirs(p: &Value) -> Option<Value> {
    let bits = |v: &Value| {
        [
            f64v(&v[0]).to_bits(),
            f64v(&v[1]).to_bits(),
            f64v(&v[2]).to_bits(),
        ]
    };
    let og = &p["on_ground"];
    Some(match p["name"].as_str().unwrap() {
        "position" => serde_json::json!(["position", bits(&p["pos"]), og]),
        "position_look" => serde_json::json!([
            "position_look",
            bits(&p["pos"]),
            f32v(&p["yaw"]).to_bits(),
            f32v(&p["pitch"]).to_bits(),
            og
        ]),
        "look" => serde_json::json!([
            "look",
            f32v(&p["yaw"]).to_bits(),
            f32v(&p["pitch"]).to_bits(),
            og
        ]),
        "flying" => serde_json::json!(["flying", og]),
        "entity_action" if p["action_name"] == "start_riding_jump" => {
            serde_json::json!(["entity_action", "start_riding_jump", p["jump_boost"]])
        }
        "entity_action" => serde_json::json!(["entity_action", p["action_name"]]),
        "abilities" => serde_json::json!(["abilities"]),
        "vehicle_move" => serde_json::json!([
            "vehicle_move",
            bits(&p["pos"]),
            f32v(&p["yaw"]).to_bits(),
            f32v(&p["pitch"]).to_bits()
        ]),
        "steer_vehicle" => serde_json::json!([
            "steer_vehicle",
            f32v(&p["sideways"]).to_bits(),
            f32v(&p["forward"]).to_bits(),
            p["jump"],
            p["sneak"]
        ]),
        _ => return None,
    })
}

struct Keys(Controls);

impl Behavior for Keys {
    fn name(&self) -> &str {
        "mounts-replay-1.12"
    }
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        ctx.set_controls(self.0);
    }
}

/// Replays every case of a mount file through the engine with entity tracking; returns
/// (cases, ticks).
fn replay_file(path: &str) -> (usize, usize) {
    let (cases, ticks, failed) = replay_file_with(path, true);
    assert!(
        failed.is_empty(),
        "{} of {cases} cases failed:\n{}",
        failed.len(),
        failed
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    (cases, ticks)
}

/// [`replay_file`] with the entity metadata store on or off: the cases, the ticks compared and
/// the failures (`"<case> tick <k>: ..."`, one per failing case).
fn replay_file_with(path: &str, metadata: bool) -> (usize, usize, Vec<String>) {
    let f = std::fs::File::open(path).unwrap();
    let mut lines = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .peekable();
    let (mut cases, mut ticks_done, mut packets, mut jumps) = (0, 0, 0, 0usize);
    let mut failed = Vec::new();
    while let Some(header) = lines.next() {
        let sc = &header;
        let name = sc["name"].as_str().unwrap().to_owned();
        let mut owned = Vec::new();
        while let Some(t) = lines.next_if(|l| l["type"] == "tick") {
            owned.push(t);
        }
        let ticks: Vec<&Value> = owned.iter().collect();
        // `GHAST_MOUNT_CASES=a,b`: only these cases (debugging).
        if let Ok(only) = std::env::var("GHAST_MOUNT_CASES")
            && !only.split(',').any(|n| n == name)
        {
            continue;
        }
        cases += 1;
        let setup = &sc["setup"];
        let mut sim = Sim12::new();
        sim.test_set_profile_name("oracle");
        // `GHAST_RECORD_REPLAYS=<dir>`: each case is recorded into `<dir>/<name>.jsonl` (an
        // oracle replay of the recording checks the recorder).
        if let Some(dir) = std::env::var_os("GHAST_RECORD_REPLAYS").filter(|_| metadata) {
            let name = sc["name"].as_str().unwrap_or("case");
            sim.test_record(&std::path::Path::new(&dir).join(format!("{name}.jsonl")));
        }
        let mut e = Engine::new(opts(GameVersion::V1_12_2), sim);
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 1,
            game_mode: GameMode::Survival,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        e.sim.set_entities(Some(
            ghast_entity::Config::default()
                .with_metadata(metadata)
                .with_equipment(false)
                .with_effects(false)
                .with_player_list(false)
                .with_player_names(true)
                .with_events(false),
        ));
        e.sim.world_packet(&login_packet()).unwrap();
        for r in sc["loaded_chunks"].as_array().unwrap() {
            let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
            for x in r[0]..=r[2] {
                for z in r[1]..=r[3] {
                    e.sim
                        .world_packet(&crate::sim::test_chunks::v1_12_2(x, z))
                        .unwrap();
                }
            }
            for x in r[0] * 16..r[2] * 16 + 16 {
                for z in r[1] * 16..r[3] * 16 + 16 {
                    e.sim.predict_air(x, 63, z);
                }
            }
        }
        for fill in sc["fills"].as_array().unwrap() {
            let v: Vec<i64> = (0..8).map(|k| fill[k].as_i64().unwrap()).collect();
            let st = ghast_data::v1_12::BlockState::from_raw_vanilla(
                ((v[6] as u16) << 4) | (v[7] as u16 & 15),
            );
            for x in v[0]..=v[3] {
                for y in v[1]..=v[4] {
                    for z in v[2]..=v[5] {
                        e.sim.test_set_block(x as i32, y as i32, z as i32, st);
                    }
                }
            }
        }
        e.handle(Inbound::Teleport(crate::common::Teleport {
            x: f64v(&setup["pos"][0]),
            y: f64v(&setup["pos"][1]),
            z: f64v(&setup["pos"][2]),
            yaw: f32v(&setup["yaw"]),
            pitch: f32v(&setup["pitch"]),
            teleport_id: None,
            ..Default::default()
        }));
        let mut p = golden::player_of(sc, ticks[0]);
        p.added_to_chunk = true;
        e.sim.test_set_player(p);
        for ev in setup["entities"].as_array().into_iter().flatten() {
            match ev["type"].as_str().unwrap() {
                "mount" => {
                    // MobSpawnS2CPacket: `(int) (clamp(v, -3.9, 3.9) * 8000)`.
                    let vel = setup["ext"].get("spawn_velocity").map_or([0; 3], |v| {
                        [0, 1, 2].map(|k| {
                            ((v[k].as_i64().unwrap() as f64 / 8000.0).clamp(-3.9, 3.9) * 8000.0)
                                as i16
                        })
                    });
                    for raw in mount_packets(ev, vel) {
                        e.sim.world_packet(&raw).unwrap();
                    }
                }
                "equip" => equip(&mut e, ev),
                _ => e.sim.world_packet(&packet(ev)).unwrap(),
            }
        }
        e.core.pose.pos = Vec3::new(p.pos[0], p.bb.min_y, p.pos[2]);
        e.core.pose.yaw = p.yaw;
        e.core.pose.pitch = p.pitch;
        e.core.ready = true;
        e.outbound().clear();
        let t0 = Instant::now();
        let mut teleport_id = 0;
        for (k, rec) in ticks.iter().enumerate().skip(1) {
            let input = &rec["input"];
            // A hand change between ticks reaches the sim at once (as after the client's
            // inventory packets): a move of the mount in the same batch is judged with it.
            let mut replies: Vec<Outbound> = Vec::new();
            for ev in input["events"].as_array().into_iter().flatten() {
                if ev["type"] == "teleport" {
                    // The server's position-look packet (1.12: with a teleport id).
                    let flags = ev.get("flags").and_then(Value::as_i64).unwrap_or(0);
                    teleport_id += 1;
                    e.handle(Inbound::Teleport(crate::common::Teleport {
                        x: f64v(&ev["pos"][0]),
                        y: f64v(&ev["pos"][1]),
                        z: f64v(&ev["pos"][2]),
                        yaw: f32v(&ev["yaw"]),
                        pitch: f32v(&ev["pitch"]),
                        flags: flags as i8,
                        relative: flags as u32,
                        teleport_id: Some(teleport_id),
                        ..Default::default()
                    }));
                    continue;
                }
                if ev["type"] == "equip" {
                    equip(&mut e, ev);
                    e.hands_changed();
                    continue;
                }
                e.sim.world_packet(&packet(ev)).unwrap();
                // The client's answer to the server's vehicle move goes out at once.
                if let Some(o) = e.sim.take_reply() {
                    replies.push(o);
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
            let out = std::mem::take(e.outbound());
            let got: Vec<Value> = replies.iter().chain(out.iter()).filter_map(ours).collect();
            let want: Vec<Value> = rec["packets"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(theirs)
                .collect();
            if std::env::var_os("GHAST_MOUNT_DEBUG").is_some() {
                let pl = e.sim.test_player();
                let wv = [0, 1, 2].map(|k| f64v(&rec["state"]["vel"][k]));
                let wp = [0, 1, 2].map(|k| f64v(&rec["state"]["pos"][k]));
                if pl.vel != wv || pl.pos != wp {
                    eprintln!(
                        "{name} tick {k}: player pos {:?} vel {:?} want {wp:?} {wv:?}",
                        pl.pos, pl.vel
                    );
                }
                for x in rec["entities"].as_array().into_iter().flatten() {
                    if let (Some(id), Some(pos)) = (x["id"].as_i64(), x.get("pos"))
                        && let Some((p, _)) = e.sim.test_near_box(id as i32)
                    {
                        let w = [0, 1, 2].map(|k| f64v(&pos[k]));
                        if id == 100 && std::env::var_os("GHAST_MOUNT_BOX").is_some() {
                            eprintln!("{name} tick {k}: near box {:?}", e.sim.test_near_box(100));
                        }
                        if p != w {
                            eprintln!("{name} tick {k}: entity {id} near {p:?} want {w:?}");
                        }
                    }
                }
            }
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
            // The mount the client moves, where vanilla has it.
            if let (Some(v), Some(want)) = (e.sim.vehicle(), rec.get("vehicle")) {
                let got = [v.pos.x, v.pos.y, v.pos.z].map(f64::to_bits);
                let want_pos = [0, 1, 2].map(|k| f64v(&want["pos"][k]).to_bits());
                if got != want_pos || v.yaw.to_bits() != f32v(&want["yaw"]).to_bits() {
                    failed.push(format!(
                        "{name} tick {k}: mount at {:?} yaw {}, want {} yaw {}",
                        v.pos, v.yaw, want["pos"], want["yaw"]
                    ));
                    break;
                }
            }
            packets += want.len();
            ticks_done += 1;
        }
    }
    eprintln!(
        "1.12.2 {path} through the engine (metadata {metadata}): {cases} cases, {ticks_done} ticks, {packets} packets identical, {jumps} jump bar releases"
    );
    (cases, ticks_done, failed)
}

/// The 1.12.2 mount goldens through the engine (entity tracking): the horse family, the llama
/// and the pig, boarding by `set_passengers`, the riding packets of every tick in vanilla order,
/// the server's corrections, moves and entity data, the dismount.
#[test]
fn mounts_match_the_oracle_1_12_2() {
    let (cases, ticks) = replay_file(&format!(
        "{}/../../tests/golden/1.12.2/mounts.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    ));
    assert!(cases > 0 && ticks > 0);
}

/// Without the entity metadata store the client cannot know a horse's status flags (tame,
/// saddled, rearing: entity data 13): boarding one, the sim takes it as tame and saddled (the
/// only horse a rider steers). The mount goldens replayed so: every case whose horse is tame
/// and saddled (flags 6) and every pig case matches; the others are exactly the ones that may
/// differ (the 1.12 goldens send no later horse flags).
#[test]
fn mounts_without_metadata_take_a_tame_saddled_horse_1_12_2() {
    let path = format!(
        "{}/../../tests/golden/1.12.2/mounts.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    // The horse flags of each case.
    let f = std::fs::File::open(&path).unwrap();
    let mut flags: std::collections::HashMap<String, Option<i64>> = Default::default();
    for l in std::io::BufReader::new(flate2::read::GzDecoder::new(f)).lines() {
        let v: Value = serde_json::from_str(&l.unwrap()).unwrap();
        if v["type"] == "scenario" {
            let m = v["setup"]["entities"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|e| e["type"] == "mount");
            let f = m.and_then(|m| (m["entity"] != "pig").then(|| m["flags"].as_i64().unwrap()));
            flags.insert(v["name"].as_str().unwrap().to_owned(), f);
        }
    }
    let (cases, ticks, failed) = replay_file_with(&path, false);
    assert!(cases > 100 && ticks > 7000, "{cases} cases, {ticks} ticks");
    let mut differ = 0;
    for f in &failed {
        let name = f.split(" tick ").next().unwrap();
        let fl = flags[name];
        assert!(
            fl.is_some_and(|v| v != 6),
            "a tame saddled horse or a pig differs without metadata: {f}"
        );
        differ += 1;
    }
    let other = flags.values().filter(|f| f.is_some_and(|v| v != 6)).count();
    eprintln!("without metadata: {differ} of {other} cases with other horse flags differ");
}

/// Boarding a mount the server moved while the client watched it, through the engine (entity
/// tracking): the watched mob's spawn velocity, interpolation, velocity packets, head yaw,
/// pushes and rearing are what the ride starts from. Without the metadata store the watched
/// state still reads the mount's own entity data; only a llama differs then (the tracker sizes
/// its box by the baby flag, entity data 12: its pushes on the player differ).
#[test]
fn mounts_board_match_the_oracle_1_12_2() {
    let path = format!(
        "{}/../../tests/golden/1.12.2/mounts_board.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let (cases, ticks, failed) = replay_file_with(&path, true);
    assert!(
        failed.is_empty(),
        "{} of {cases} cases failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
    assert!(cases >= 16 && ticks >= 800, "{cases} cases, {ticks} ticks");
    // The mount type of each case.
    let f = std::fs::File::open(&path).unwrap();
    let mut types: std::collections::HashMap<String, String> = Default::default();
    for l in std::io::BufReader::new(flate2::read::GzDecoder::new(f)).lines() {
        let v: Value = serde_json::from_str(&l.unwrap()).unwrap();
        if v["type"] == "scenario" {
            let m = v["setup"]["entities"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|e| e["type"] == "mount")
                .unwrap();
            types.insert(
                v["name"].as_str().unwrap().to_owned(),
                m["entity"].as_str().unwrap().to_owned(),
            );
        }
    }
    let (_, _, failed) = replay_file_with(&path, false);
    for f in &failed {
        let name = f.split(" tick ").next().unwrap();
        assert_eq!(types[name], "llama", "without metadata: {f}");
    }
}

/// The server's dismount of a horse or pig with a placement above the ground, through the engine.
#[test]
fn mounts_dismounts_match_the_oracle_1_12_2() {
    let (cases, ticks) = replay_file(&format!(
        "{}/../../tests/golden/1.12.2/mounts_dismounts.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    ));
    assert!(cases >= 28 && ticks > 1000, "{cases} cases, {ticks} ticks");
}

/// The cached boarding fuzz (`oracle/cache/1.12.2/fuzz-mount-boards/`, git-ignored) through the
/// engine.
#[test]
#[ignore = "needs the cached oracle runs"]
fn mounts_board_cache_match_the_oracle_1_12_2() {
    let dir = format!(
        "{}/../../oracle/cache/1.12.2/fuzz-mount-boards",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".jsonl.gz"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    let (mut cases, mut ticks) = (0, 0);
    for f in files {
        let (c, t) = replay_file(f.to_str().unwrap());
        cases += c;
        ticks += t;
    }
    eprintln!("1.12.2 boarding cache through the engine: {cases} cases, {ticks} ticks");
}

/// The cached mount fuzz (`oracle/cache/1.12.2/fuzz-mounts/`, git-ignored) through the engine.
#[test]
#[ignore = "needs the cached oracle runs"]
fn mounts_cache_match_the_oracle_1_12_2() {
    let dir = format!(
        "{}/../../oracle/cache/1.12.2/fuzz-mounts",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".jsonl.gz"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    let (mut cases, mut ticks) = (0, 0);
    for f in files {
        let (c, t) = replay_file(f.to_str().unwrap());
        cases += c;
        ticks += t;
    }
    eprintln!("1.12.2 mount fuzz cache through the engine: {cases} cases, {ticks} ticks");
}
