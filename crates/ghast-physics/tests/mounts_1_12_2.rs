//! Replays the 1.12.2 living-mount vectors (`tests/golden/1.12.2/mounts.jsonl.gz`, oracle
//! `Mounts.java`) bit for bit: the player, the mount it rides (`vehicle`), the rider's jump bar
//! (`rider`) and every packet of each tick. The cached 1.12.2 mount fuzz
//! (`oracle/cache/1.12.2/fuzz-mounts/`) is replayed here too (`mounts_cache_1_12_2`), not by
//! `tests/fuzz_cache.rs`.
#![cfg(feature = "v1_12")]
#![recursion_limit = "256"]

mod common;

use common::v112::{player_of, state_json, world_of};
use common::{Case, Mismatch, Summary, b, cases, diff, f3, f32_of, f64_of, i, jf32, jf64, keys_of};
use ghast_physics::v1_12::{self, Mount, MountKind, RiderJump};
use ghast_physics::{Packet, Packets, TickInput};
use serde_json::{Value, json};

/// The packets the replay produces.
const PACKETS: [&str; 8] = [
    "entity_action",
    "abilities",
    "flying",
    "position",
    "look",
    "position_look",
    "steer_vehicle",
    "vehicle_move",
];

/// The mount's entity id in the cases.
const MOUNT: i64 = 100;

fn aabb_of(v: &Value) -> ghast_physics::math::Aabb {
    let c: Vec<f64> = v.as_array().unwrap().iter().map(f64_of).collect();
    ghast_physics::math::Aabb::new(c[0], c[1], c[2], c[3], c[4], c[5])
}

fn packet_json(p: &Packet) -> Value {
    match *p {
        Packet::StartRidingJump { strength } => json!({
            "name": "entity_action", "action": 5, "action_name": "start_riding_jump", "jump_boost": strength,
        }),
        Packet::MoveVehicle {
            pos, yaw, pitch, ..
        } => json!({
            "name": "vehicle_move", "pos": [jf64(pos[0]), jf64(pos[1]), jf64(pos[2])],
            "yaw": jf32(yaw), "pitch": jf32(pitch),
        }),
        ref other => common::packet_json(other),
    }
}

/// The angle a byte of the spawn packet carries (`floor(a * 256 / 360)` as a byte, back to degrees).
fn angle(a: f32) -> f32 {
    let byte = (a * 256.0 / 360.0) as i32 as i8;
    (i32::from(byte) * 360) as f32 / 256.0
}

fn mount_json(m: &Mount, bar: &RiderJump) -> (Value, Value) {
    let bd = m.body();
    let bb = m.bb();
    let mut v = json!({
        "pos": [jf64(bd.pos[0]), jf64(bd.pos[1]), jf64(bd.pos[2])],
        "vel": [jf64(bd.vel[0]), jf64(bd.vel[1]), jf64(bd.vel[2])],
        "yaw": jf32(bd.yaw), "pitch": jf32(bd.pitch),
        "body_yaw": jf32(m.body_yaw), "head_yaw": jf32(m.head_yaw),
        "bb": [jf64(bb.min_x), jf64(bb.min_y), jf64(bb.min_z), jf64(bb.max_x), jf64(bb.max_y), jf64(bb.max_z)],
        "on_ground": bd.on_ground, "horizontal_collision": bd.horizontal_collision,
        "vertical_collision": bd.vertical_collision, "fall_distance": jf32(bd.fall_distance),
        "touching_water": bd.touching_water, "in_web": bd.in_web,
        "step_height": jf32(m.step_height()),
        "movement_speed": jf32(m.movement_speed()), "flying_speed": jf32(bd.flying_speed),
        "jump_cooldown": bd.jump_cooldown,
        "sideways_speed": jf32(bd.sideways_speed), "upward_speed": jf32(bd.upward_speed),
        "forward_speed": jf32(bd.forward_speed),
        "speed_attr": jf64(m.speed_attr()), "steers": m.steered(), "controlled": m.steered(),
        "body_ticks": m.body_control().0, "body_last_head_yaw": jf32(m.body_control().1),
    });
    if m.kind().horse_family() {
        let (jp, jumping, sliding) = m.jump_state();
        let (rt, ra, pra) = m.rearing();
        v["flags"] = json!(m.flags);
        v["jump_strength"] = jf64(m.jump_strength());
        v["jump_power"] = jf32(jp);
        v["horse_jumping"] = json!(jumping);
        v["stand_sliding"] = json!(sliding);
        v["rear_ticks"] = json!(rt);
        v["rear_amount"] = jf32(ra);
        v["prev_rear_amount"] = jf32(pra);
    } else {
        let (on, t, total) = m.boost();
        v["saddled"] = json!(m.saddled);
        v["boosting"] = json!(on);
        v["boost_ticks"] = json!(t);
        v["boost_total"] = json!(total);
    }
    (
        v,
        json!({"jump_bar": jf32(bar.bar), "jump_ticks": bar.ticks}),
    )
}

/// What the case's mount spawn packet gives: the mount at its spawn state with its entity data
/// (`ext`: the header's `setup.ext`; with `watch` the mount is only watched until the ride).
fn spawn_mount(e: &Value, ext: &Value) -> Mount {
    let kind = MountKind::from_name(e["entity"].as_str().unwrap()).expect("mount kind");
    let yaw = angle(f32_of(&e["yaw"]));
    // MobSpawnS2CPacket: `(int) (clamp(v, -3.9, 3.9) * 8000)`; the client: `raw / 8000.0F`.
    let vel = ext.get("spawn_velocity").map_or([0.0; 3], |v| {
        [0, 1, 2].map(|k| {
            let raw = ((i(&v[k]) as f64 / 8000.0).clamp(-3.9, 3.9) * 8000.0) as i32;
            f64::from(raw as f32 / 8000.0)
        })
    });
    let mut m = if ext.get("watch").and_then(Value::as_bool) == Some(true) {
        Mount::watched(kind, f3(&e["pos"]), yaw, 0.0, yaw, vel)
    } else {
        Mount::new(kind, f3(&e["pos"]), yaw, 0.0, yaw, vel)
    };
    if kind.horse_family() {
        m.apply_flags(i(&e["flags"]) as u8);
        m.apply_jump_strength(f64_of(&e["jump"]));
    } else {
        m.apply_saddle(b(&e["saddle"]));
    }
    m.apply_speed_attribute(f64_of(&e["speed"]), &[]);
    m
}

/// The hands' carrot on a stick from an `equip` event.
fn equip(e: &Value, hands: &mut [bool; 2]) {
    let carrot = e.get("item").and_then(Value::as_str) == Some("carrot_on_a_stick");
    match e["slot"].as_str().unwrap() {
        "mainhand" => hands[0] = carrot,
        "offhand" => hands[1] = carrot,
        other => panic!("slot {other}"),
    }
}

fn replay(case: &Case) -> Result<usize, Mismatch> {
    let name = case.header["name"].as_str().unwrap_or("?").to_string();
    let world = world_of(&case.header);
    let t0 = &case.ticks[0];
    let mut p = player_of(&case.header, t0);
    p.added_to_chunk = ghast_physics::BlockView::is_chunk_loaded(
        &world,
        (p.pos[0].floor() as i32) >> 4,
        (p.pos[2].floor() as i32) >> 4,
    );
    let mm = |tick: i64, (field, expected, actual): (String, String, String)| Mismatch {
        case: name.clone(),
        tick,
        field,
        expected,
        actual,
    };
    if let Some(d) = diff("state", &t0["state"], &state_json(&p, &world, false)) {
        return Err(mm(0, d));
    }
    let mut x = v1_12::PlayerExt::new();
    let mut bar = RiderJump::default();
    let mut hands = [false; 2];
    let mut spawned: Option<Mount> = None;
    let ext = &case.header["setup"]["ext"];
    let watching = ext.get("watch").and_then(Value::as_bool) == Some(true);
    for e in case.header["setup"]["entities"]
        .as_array()
        .into_iter()
        .flatten()
    {
        match e["type"].as_str().unwrap() {
            "mount" => spawned = Some(spawn_mount(e, ext)),
            "equip" => equip(e, &mut hands),
            // Other entities come with the tick records.
            "spawn" => {}
            other => panic!("setup event {other}"),
        }
    }
    let mut mount: Option<Mount> = None;
    let mut out = Packets::new();
    for rec in &case.ticks[1..] {
        let t = rec["t"].as_i64().unwrap();
        let input = &rec["input"];
        out.clear();
        let mut sent: Vec<Value> = Vec::new();
        for e in input
            .get("events")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match e["type"].as_str().unwrap() {
                "ride" => {
                    let on = e["passengers"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v.as_i64() == Some(1));
                    if on && mount.is_none() {
                        mount = spawned.take();
                        if let Some(m) = &mut mount {
                            m.board();
                            m.carrot = hands[0] || hands[1];
                        }
                    } else if !on && mount.is_some() {
                        spawned = mount.take();
                        if let Some(m) = &mut spawned {
                            m.leave();
                        }
                    }
                }
                "teleport" => {
                    // The server's position-look (1.12: the rider stays seated until the server's
                    // set-passengers; the reply is a position-look).
                    let flags = e.get("flags").and_then(Value::as_u64).unwrap_or(0);
                    let rel = [0, 1, 2, 3, 4].map(|bit| flags & (1 << bit) != 0);
                    let reply = p.apply_teleport(
                        f3(&e["pos"]),
                        f32_of(&e["yaw"]),
                        f32_of(&e["pitch"]),
                        rel,
                    );
                    sent.push(packet_json(&reply));
                }
                "vehicle_move" => {
                    if let Some(m) = &mut mount
                        && let Some(reply) =
                            m.server_move(f3(&e["pos"]), f32_of(&e["yaw"]), f32_of(&e["pitch"]))
                    {
                        sent.push(packet_json(&reply));
                    }
                }
                "entity_move" => {
                    let yaw = (f32_of(&e["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
                    if let Some(m) = mount.as_mut().or(spawned.as_mut()) {
                        m.server_teleport(f3(&e["pos"]), yaw, 0, b(&e["on_ground"]));
                    }
                }
                "entity_rel_move" => {
                    if let Some(m) = mount.as_mut().or(spawned.as_mut()) {
                        m.server_update(
                            [i(&e["dx"]) as i16, i(&e["dy"]) as i16, i(&e["dz"]) as i16],
                            None,
                            b(&e["on_ground"]),
                        );
                    }
                }
                "horse_flags" => {
                    if let Some(m) = mount.as_mut().or(spawned.as_mut()) {
                        m.apply_flags(i(&e["flags"]) as u8);
                    }
                }
                "pig_boost" => {
                    if let Some(m) = mount.as_mut().or(spawned.as_mut()) {
                        m.apply_boost(i(&e["time"]));
                    }
                }
                "mount_velocity" => {
                    if let Some(m) = mount.as_mut().or(spawned.as_mut()) {
                        m.server_velocity(i(&e["x"]) as i16, i(&e["y"]) as i16, i(&e["z"]) as i16);
                    }
                }
                "mount_head" => {
                    let yaw = (f32_of(&e["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
                    if let Some(m) = mount.as_mut().or(spawned.as_mut()) {
                        m.server_head_yaw(yaw);
                    }
                }
                "mount_move_look" | "mount_look" => {
                    let yaw = (f32_of(&e["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
                    let d = if e["type"] == "mount_look" {
                        [0; 3]
                    } else {
                        [i(&e["dx"]) as i16, i(&e["dy"]) as i16, i(&e["dz"]) as i16]
                    };
                    // A look packet has no deltas: `onEntityUpdate` targets the server position.
                    if let Some(m) = mount.as_mut().or(spawned.as_mut()) {
                        m.server_update(d, Some((yaw, 0)), b(&e["on_ground"]));
                    }
                }
                "equip" => {
                    equip(e, &mut hands);
                    if let Some(m) = &mut mount {
                        m.carrot = hands[0] || hands[1];
                    }
                }
                other => panic!("unknown event {other}"),
            }
        }
        let (keys, using_item) = keys_of(input["keys"].as_str().unwrap());
        let ti = TickInput {
            keys,
            yaw: f32_of(&input["yaw"]),
            pitch: f32_of(&input["pitch"]),
            using_item,
        };
        // The entities after the one that ticks the player (the mount while riding, else the
        // player itself) in the world's entity list: solid as they are before their own ticks,
        // pushing the player after them.
        let anchor = if mount.is_some() { Some(MOUNT) } else { None };
        let mut solid = Vec::new();
        let mut pushers: Vec<(i64, v1_12::Pusher)> = Vec::new();
        let mut after = false;
        for e in rec
            .get("entities")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let is_anchor = match anchor {
                Some(id) => e["id"].as_i64() == Some(id),
                None => e.get("player").is_some(),
            };
            if is_anchor {
                after = true;
                continue;
            }
            if !after || e.get("player").is_some() || e.get("removed").is_some() {
                continue;
            }
            let name = e["type"].as_str().unwrap();
            if v1_12::collides(name) && e.get("alive").is_none_or(b) {
                solid.push(aabb_of(&e["pre"]));
            }
            let living = !matches!(name, "boat" | "item" | "minecart");
            if let Some(kind) = v1_12::push_kind(name, living) {
                pushers.push((
                    e["id"].as_i64().unwrap_or(0),
                    v1_12::Pusher::new(f3(&e["pos"]), aabb_of(&e["post"]), kind),
                ));
            }
        }
        match &mut mount {
            Some(m) => {
                m.carrot = hands[0] || hands[1];
                v1_12::tick_mount(
                    &mut p, &mut x, &mut bar, m, &solid, &solid, &ti, &world, &mut out,
                );
            }
            None => {
                // Not riding: the bar is 0 (`isRidingHorse` is false), the counter is kept.
                bar.bar = 0.0;
                v1_12::tick_ext(
                    &mut p,
                    &mut x,
                    &ti,
                    &world,
                    &v1_12::Options::default(),
                    &solid,
                    &mut out,
                );
            }
        }
        // A watched mount ticks after the player (it joined the world after it).
        let watched_now = watching && mount.is_none() && spawned.is_some();
        if watched_now {
            v1_12::tick_watched(spawned.as_mut().unwrap(), &world);
        }
        if p.added_to_chunk {
            for (id, q) in &pushers {
                let push = v1_12::push_by_with(&mut p, &world, q);
                if let (Some(v), true) = (push, *id == MOUNT && watched_now) {
                    spawned.as_mut().unwrap().pushed_player(v);
                }
            }
        }
        sent.extend(out.as_slice().iter().map(packet_json));
        if let Some(d) = diff("state", &rec["state"], &state_json(&p, &world, using_item)) {
            return Err(mm(t, d));
        }
        match (rec.get("vehicle"), &mount) {
            (Some(want), Some(m)) => {
                let (got, rider) = mount_json(m, &bar);
                let mut want = want.clone();
                if let Some(o) = want.as_object_mut() {
                    o.remove("id");
                    o.remove("type");
                }
                if let Some(d) = diff("vehicle", &want, &got) {
                    return Err(mm(t, d));
                }
                if let Some(d) = diff("rider", &rec["rider"], &rider) {
                    return Err(mm(t, d));
                }
            }
            (None, None) => {
                let rider = json!({"jump_bar": jf32(bar.bar), "jump_ticks": bar.ticks});
                if let Some(d) = diff("rider", &rec["rider"], &rider) {
                    return Err(mm(t, d));
                }
                if let (Some(want), Some(m)) = (rec.get("watched"), &spawned) {
                    let (got, _) = mount_json(m, &bar);
                    let mut want = want.clone();
                    if let Some(o) = want.as_object_mut() {
                        o.remove("id");
                        o.remove("type");
                    }
                    if let Some(d) = diff("watched", &want, &got) {
                        return Err(mm(t, d));
                    }
                }
            }
            (w, _) => {
                return Err(mm(
                    t,
                    (
                        "vehicle".into(),
                        format!("{}", w.is_some()),
                        format!("{}", mount.is_some()),
                    ),
                ));
            }
        }
        let expected: Vec<Value> = rec["packets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| PACKETS.contains(&p["name"].as_str().unwrap_or("")))
            .cloned()
            .collect();
        if let Some(d) = diff("packets", &Value::Array(expected), &Value::Array(sent)) {
            return Err(mm(t, d));
        }
    }
    Ok(case.ticks.len() - 1)
}

fn replay_file(path: &std::path::Path) -> Summary {
    let mut s = Summary::default();
    for case in cases(path) {
        s.cases += 1;
        match replay(&case) {
            Ok(n) => s.ticks += n,
            Err(m) => s.failures.push(m),
        }
    }
    s
}

fn check(path: &std::path::Path) {
    let s = replay_file(path);
    for f in s.failures.iter().take(10) {
        eprintln!("MISMATCH {f}: expected {} got {}", f.expected, f.actual);
    }
    eprintln!(
        "{}: {} cases, {} ticks matched, {} cases differ",
        path.display(),
        s.cases,
        s.ticks,
        s.failures.len()
    );
    assert!(s.cases > 0, "no cases in {}", path.display());
    assert!(
        s.failures.is_empty(),
        "{} of {} cases differ from vanilla (first: {})",
        s.failures.len(),
        s.cases,
        s.failures[0]
    );
}

/// Riding living mounts: the horse family (walking, the jump bar and the jump, rearing, steps,
/// water, grounds, falls, ceilings, no saddle, the server's saddle and rearing changes,
/// corrections and dismount), the llama (never steered) and the pig (carrot on a stick, boosts,
/// ladders, water): hand cases + the golden mount fuzz.
#[test]
fn mounts_1_12_2() {
    let path = std::env::var_os("GHAST_MOUNTS_FILE").map_or_else(
        || common::repo_root().join("tests/golden/1.12.2/mounts.jsonl.gz"),
        std::path::PathBuf::from,
    );
    check(&path);
}

/// The larger cached mount fuzz (`oracle/cache/1.12.2/fuzz-mounts/*.jsonl.gz`, git-ignored; made
/// with `MC=1.12.2 oracle/run.sh fuzz --mounts true ...`, see the crate README).
/// The server takes the player off a horse or a pig and places it above the ground on, beside or
/// off the mount, the teleport before or after the set-passengers packet; then the free ticks.
#[test]
fn mounts_dismounts_1_12_2() {
    check(&common::repo_root().join("tests/golden/1.12.2/mounts_dismounts.jsonl.gz"));
}

/// Boarding a mount the server moved while the client watched it: the mob's client tick without
/// a rider up to the set-passengers packet (interpolation, velocity packets and their decay, head
/// yaw, its pushes on the player, rearing), then the ride (golden board fuzz).
#[test]
fn mounts_board_1_12_2() {
    check(&common::repo_root().join("tests/golden/1.12.2/mounts_board.jsonl.gz"));
}

/// The cached boarding fuzz (`oracle/cache/1.12.2/fuzz-mount-boards/*.jsonl.gz`, git-ignored;
/// `MC=1.12.2 oracle/run.sh fuzz --mount-boards true ...`).
#[test]
#[ignore = "needs the cached oracle runs"]
fn mounts_board_cache_1_12_2() {
    let dir = common::repo_root().join("oracle/cache/1.12.2/fuzz-mount-boards");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".jsonl.gz"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no cached runs in {}", dir.display());
    for f in files {
        check(&f);
    }
}

#[test]
#[ignore = "needs the cached oracle runs"]
fn mounts_cache_1_12_2() {
    let dir = common::repo_root().join("oracle/cache/1.12.2/fuzz-mounts");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".jsonl.gz"))
        .collect();
    files.sort();
    assert!(
        !files.is_empty(),
        "no cached mount runs in {}",
        dir.display()
    );
    for f in files {
        check(&f);
    }
}
