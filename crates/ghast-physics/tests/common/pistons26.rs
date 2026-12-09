//! Replay of the modern piston goldens (`pistons.jsonl.gz`, oracle `Pistons.java` of the shared
//! modern harness): block events, block updates and set-time packets drive the client's pistons;
//! every tick the player, the moving blocks in ticking order and the watched region's block
//! changes are compared, and the other entities' boxes and positions after the moving blocks
//! moved them.

use ghast_physics::modern::{self, PlayerExt, PlayerState};
use ghast_physics::{Packets, TickInput};
use serde_json::{Value, json};

use super::v261::{PACKETS_26, aabb_of, ext_of, packet_json, player_of, state_json_ext, world_of};
use super::{Case, Mismatch, diff, f3, f32_of, i, jf32, jf64, keys_of};

/// Replays a piston-format golden of `version` (`replay` is the version's file replay) and fails
/// on any difference (skipped when the file is missing).
pub fn check_file(version: &str, file: &str, replay: fn(&std::path::Path) -> PistonSummary) {
    let path = super::repo_root()
        .join("tests/golden")
        .join(version)
        .join(file);
    if !path.exists() {
        eprintln!("skipped: {} not found", path.display());
        return;
    }
    let s = replay(&path);
    for f in s.failures.iter().take(40) {
        eprintln!("MISMATCH {f}");
    }
    eprintln!(
        "{file}: {} cases, {} ticks matched, {} with a push, {} differ",
        s.cases,
        s.ticks,
        s.pushed,
        s.failures.len()
    );
    assert!(
        s.failures.is_empty(),
        "{} of {} cases in {file} differ",
        s.failures.len(),
        s.cases
    );
}

/// How a case ended.
#[derive(Default)]
pub struct PistonSummary {
    pub cases: usize,
    pub ticks: usize,
    /// Cases cut where a moving block reached another entity.
    pub cut: usize,
    /// Cases in which a tick had a piston push or carry the player (moved it by a piston).
    pub pushed: usize,
    pub failures: Vec<Mismatch>,
}

macro_rules! piston_replay {
    ($replay:ident, $file:ident, $row:ty, $pm:path, $data:path, $codes:expr) => {
        /// Replays one piston case: `Ok((ticks compared, cut, pushed))`.
        pub fn $replay(case: &Case) -> Result<(usize, bool, bool), Mismatch> {
            use $data as ver;
            use $pm as pm;
            type R = $row;
            let name = case.header["name"].as_str().unwrap_or("?").to_string();
            let mut world = world_of::<R>(&case.header);
            let t0 = &case.ticks[0];
            let mut p: PlayerState = player_of(&case.header, t0);
            let mut x: PlayerExt = ext_of(&case.header, t0);
            let mm = |tick: i64, (field, expected, actual): (String, String, String)| Mismatch {
                case: name.clone(),
                tick,
                field,
                expected,
                actual,
            };
            if let Some(d) = diff("state", &t0["state"], &state_json_ext::<R>(&p, &x, &world, false)) {
                return Err(mm(0, d));
            }
            let watch: Vec<i32> = case.header["setup"]["ext"]["pistons"]["watch"]
                .as_array()
                .unwrap()
                .iter()
                .map(i)
                .collect();
            let snap = |w: &modern::ModernMemoryWorld<ver::BlockState>| {
                let mut v = Vec::new();
                for x in watch[0]..=watch[3] {
                    for y in watch[1]..=watch[4] {
                        for z in watch[2]..=watch[5] {
                            v.push(ghast_physics::BlockView::block(w, x, y, z).id());
                        }
                    }
                }
                v
            };
            let mut snapshot = snap(&world);
            let mut pistons = pm::Pistons::new();
            let mut edits: pm::Edits = Vec::new();
            let mut time: i64 = 0;
            let mut out = Packets::new();
            let mut pushed = false;
            let mut carries: std::collections::HashMap<i64, pm::PistonCarry> = Default::default();
            let apply = |world: &mut modern::ModernMemoryWorld<ver::BlockState>, edits: &mut pm::Edits| {
                for (q, s) in edits.drain(..) {
                    world.set_raw(q[0], q[1], q[2], s.id());
                }
            };
            for rec in &case.ticks[1..] {
                let t = rec["t"].as_i64().unwrap();
                let input = &rec["input"];
                out.clear();
                if let Some(events) = input.get("events").and_then(Value::as_array) {
                    for e in events {
                        match e["type"].as_str().unwrap() {
                            "block_action" => {
                                let q = e["pos"].as_array().unwrap();
                                let pos = [i(&q[0]), i(&q[1]), i(&q[2])];
                                // GHAST_SHULKER_BEFORE: replay as before the lids were modelled
                                // (a shulker box ignores its block event).
                                if std::env::var_os("GHAST_SHULKER_BEFORE").is_some()
                                    && ghast_physics::BlockView::block(&world, pos[0], pos[1], pos[2])
                                        .block()
                                        .name()
                                        .ends_with("shulker_box")
                                {
                                    continue;
                                }
                                pistons.block_event(
                                    &world,
                                    &p.level,
                                    pos,
                                    i(&e["action"]) as u8,
                                    i(&e["data"]) as u8,
                                    &mut edits,
                                );
                                apply(&mut world, &mut edits);
                            }
                            "block_change" => {
                                let q = e["pos"].as_array().unwrap();
                                let pos = [i(&q[0]), i(&q[1]), i(&q[2])];
                                let old = ghast_physics::BlockView::block(&world, pos[0], pos[1], pos[2]);
                                let new = ver::BlockState::from_id(i(&e["raw"]) as u16).unwrap();
                                world.set_raw(pos[0], pos[1], pos[2], new.id());
                                pistons.block_changed(pos, old, new);
                            }
                            "world_time" => time = e["time"].as_i64().unwrap(),
                            "spawn" | "entity_move" | "remove_entity" => {}
                            other => panic!("unknown event {other}"),
                        }
                    }
                }
                let (keys, _) = keys_of(input["keys"].as_str().unwrap());
                let ti = TickInput {
                    keys,
                    yaw: f32_of(&input["yaw"]),
                    pitch: f32_of(&input["pitch"]),
                    using_item: false,
                };
                // Other entities: their boxes after their own tick (`entities_mid`) for those that
                // tick before the player, before their tick (`pre`) for the others.
                let mid: std::collections::HashMap<i64, &Value> = rec["pistons"]
                    .get("entities_mid")
                    .and_then(Value::as_array)
                    .map(|l| l.iter().map(|e| (e["id"].as_i64().unwrap(), e)).collect())
                    .unwrap_or_default();
                let mut colliders: Vec<(i64, ghast_physics::math::Aabb)> = Vec::new();
                let mut after: Vec<modern::Pusher> = Vec::new();
                if let Some(ents) = rec.get("entities").and_then(Value::as_array) {
                    let mut before_player = true;
                    for e in ents {
                        if e.get("player").is_some() {
                            before_player = false;
                            continue;
                        }
                        let id = e["id"].as_i64().unwrap();
                        let ty = e["type"].as_str().unwrap();
                        let living = ghast_data::v26_1::entity_by_name(ty)
                            .and_then(|i| ghast_data::v26_1::entity_type(i.id))
                            .is_some_and(|t| t.is_living());
                        let m = mid.get(&id);
                        let own = m.map(|m| aabb_of(&m["post"]));
                        let own_pos = m.map(|m| f3(&m["pos"]));
                        let at_tick = if before_player { own } else { e.get("pre").map(aabb_of) };
                        let order = e.get("query_order").and_then(Value::as_i64).unwrap_or(i64::MAX);
                        if modern::collides_26_1(ty)
                            && e["alive"].as_bool().unwrap_or(false)
                            && let Some(bb) = at_tick
                        {
                            colliders.push((order, bb));
                        }
                        if let (Some(kind), Some(bb), Some(pos)) =
                            (modern::push_kind_26_1(ty, living), own, own_pos)
                        {
                            let pusher = modern::Pusher::new(pos, bb, kind);
                            if before_player {
                                modern::push_by::<R, _>(&mut p, &x, &world, &pusher);
                            } else {
                                after.push(pusher);
                            }
                        }
                    }
                }
                colliders.sort_by_key(|c| c.0);
                let colliders: Vec<ghast_physics::math::Aabb> = colliders.into_iter().map(|c| c.1).collect();
                let around = modern::Surroundings::new().with_entities(&colliders);
                if pistons.is_empty() {
                    modern::tick_in::<R, _>(&mut p, &mut x, &around, &ti, &world, &mut out);
                } else {
                    pm::tick_player_among_pistons(&mut p, &mut x, &around, &ti, &world, &pistons, &mut out);
                }
                for pusher in &after {
                    modern::push_by::<R, _>(&mut p, &x, &world, pusher);
                }
                // The other entities as the block entities find them, in search order.
                let query: Vec<i64> = rec["pistons"]
                    .get("query")
                    .and_then(Value::as_array)
                    .map(|l| l.iter().map(|v| v.as_i64().unwrap()).collect())
                    .unwrap_or_default();
                let types: std::collections::HashMap<i64, String> = rec
                    .get("entities")
                    .and_then(Value::as_array)
                    .map(|l| {
                        l.iter()
                            .filter(|e| e.get("player").is_none())
                            .map(|e| (e["id"].as_i64().unwrap(), e["type"].as_str().unwrap().to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut ids: Vec<i64> = Vec::new();
                let mut list: Vec<pm::PistonEntity> = Vec::new();
                let mut rank = 0;
                for id in &query {
                    if *id == 1 {
                        rank = list.len();
                        continue;
                    }
                    let (Some(m), Some(ty)) = (mid.get(id), types.get(id)) else {
                        continue;
                    };
                    let dims = ghast_data::v26_1::vanilla_entity_size(ty)
                        .and_then(|v| v.default_dimensions())
                        .map_or((0.6, 1.8), |d| (d.width, d.height));
                    // The dump's push reaction in 26.1's order (normal, destroy, block, ignore, push only).
                    let reaction = $codes[i(&m["piston"]) as usize];
                    let vehicle = ty.ends_with("_boat") || ty.ends_with("_raft") || ty.ends_with("minecart");
                    let w = f64::from(dims.0 / 2.0);
                    list.push(pm::PistonEntity {
                        bb: aabb_of(&m["post"]),
                        pos: f3(&m["pos"]),
                        local: ghast_physics::math::Aabb::new(-w, 0.0, -w, w, f64::from(dims.1), w),
                        snaps: ty == "shulker",
                        on_ground: m["on_ground"].as_bool().unwrap(),
                        supported_by: None,
                        step_height: f32_of(&m["step"]),
                        moved: reaction != 3,
                        normal: reaction == 0,
                        collidable: m["collidable"].as_bool().unwrap(),
                        pushable: m["pushable"].as_bool().unwrap(),
                        hits_pushable: vehicle,
                        carry: carries.get(id).copied().unwrap_or_default(),
                        resectioned: false,
                    });
                    ids.push(*id);
                }
                let deferred = !pistons.is_empty();
                let before = p.pos;
                let vel = p.vel;
                let none = modern::Surroundings::new();
                pistons.tick_after_entities_among(
                    &mut p,
                    &mut x,
                    &none,
                    &mut list,
                    pm::PlayerPlace { rank },
                    &world,
                    time,
                    &mut edits,
                );
                if p.pos != before || p.vel != vel {
                    pushed = true;
                }
                if deferred {
                    pm::send_after_pistons(&mut p, &mut out);
                }
                for (id, o) in ids.iter().zip(&list) {
                    carries.insert(*id, o.carry);
                }
                apply(&mut world, &mut edits);
                time += 1;
                // Every other entity's box and position after the moving blocks.
                if let Some(ents) = rec.get("entities").and_then(Value::as_array) {
                    for e in ents {
                        let Some(k) = e["id"].as_i64().and_then(|id| ids.iter().position(|j| *j == id)) else {
                            continue;
                        };
                        let o = &list[k];
                        let got = json!({
                            "post": [jf64(o.bb.min_x), jf64(o.bb.min_y), jf64(o.bb.min_z), jf64(o.bb.max_x), jf64(o.bb.max_y), jf64(o.bb.max_z)],
                            "pos": [jf64(o.pos[0]), jf64(o.pos[1]), jf64(o.pos[2])],
                        });
                        let want = json!({"post": e["post"], "pos": e["pos"]});
                        if let Some(d) = diff(&format!("entity {}", ids[k]), &want, &got) {
                            return Err(mm(t, d));
                        }
                    }
                }
                if let Some(d) = diff("state", &rec["state"], &state_json_ext::<R>(&p, &x, &world, false)) {
                    return Err(mm(t, d));
                }
                let want = &rec["pistons"];
                let moving: Vec<Value> = pistons
                    .iter()
                    .map(|m| {
                        json!({
                            "pos": m.pos,
                            "pushed": m.pushed.id(),
                            "facing": m.facing,
                            "extending": m.extending,
                            "source": m.source,
                            "progress": jf32(m.progress),
                            "last_progress": jf32(m.last_progress),
                            "hold": m.hold,
                        })
                    })
                    .collect();
                let now = snap(&world);
                let mut changes = Vec::new();
                let mut k = 0;
                for x in watch[0]..=watch[3] {
                    for y in watch[1]..=watch[4] {
                        for z in watch[2]..=watch[5] {
                            if now[k] != snapshot[k] {
                                changes.push(json!([x, y, z, now[k]]));
                            }
                            k += 1;
                        }
                    }
                }
                snapshot = now;
                let mut got = json!({"moving": moving, "changes": changes});
                for k in ["entities_mid", "query", "player_section"] {
                    if let Some(m) = want.get(k) {
                        got[k] = m.clone();
                    }
                }
                let sorted;
                let want = if let Some(l) = want.get("lids").and_then(Value::as_array) {
                    // Shulker box lids, compared by position: vanilla lists them in the level's
                    // ticker order, the model in event order.
                    let mut w = want.clone();
                    let mut l = l.clone();
                    l.sort_by_key(|v| v["pos"].to_string());
                    w["lids"] = Value::Array(l);
                    let mut lids: Vec<_> = pistons.lids().collect();
                    lids.sort_by_key(|l| json!(l.pos).to_string());
                    got["lids"] = lids
                        .into_iter()
                        .map(|l| {
                            json!({
                                "pos": l.pos,
                                "stage": l.stage,
                                "progress": jf32(l.progress),
                                "last_progress": jf32(l.last_progress),
                            })
                        })
                        .collect();
                    sorted = w;
                    &sorted
                } else {
                    want
                };
                if let Some(d) = diff("pistons", want, &got) {
                    if std::env::var_os("GHAST_DEBUG_PISTONS").is_some() {
                        eprintln!("ours {got}\nwant {want}");
                    }
                    return Err(mm(t, d));
                }
                let sent: Vec<Value> = out.as_slice().iter().map(packet_json).collect();
                let expected: Vec<Value> = rec["packets"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|p| PACKETS_26.contains(&p["name"].as_str().unwrap_or("")))
                    .cloned()
                    .collect();
                if let Some(d) = diff("packets", &Value::Array(expected), &Value::Array(sent)) {
                    return Err(mm(t, d));
                }
            }
            Ok((case.ticks.len() - 1, false, pushed))
        }

        /// Replays every case of a piston file.
        pub fn $file(path: &std::path::Path) -> PistonSummary {
            let mut s = PistonSummary::default();
            for case in super::cases(path) {
                // Pistons around the riding player (`piston_ride_*`): the vehicle, the pushes
                // of the other entities and the flags are the engine's (its replay of this
                // file runs them).
                if case.header["name"]
                    .as_str()
                    .is_some_and(|n| n.starts_with("piston_ride_"))
                {
                    continue;
                }
                s.cases += 1;
                match $replay(&case) {
                    Ok((n, cut, pushed)) => {
                        s.ticks += n;
                        s.cut += usize::from(cut);
                        s.pushed += usize::from(pushed);
                    }
                    Err(m) => s.failures.push(m),
                }
            }
            s
        }
    };
}

piston_replay!(
    replay_26_1,
    replay_file_26_1,
    modern::V26_1,
    ghast_physics::modern::piston::v26_1,
    ghast_data::v26_1,
    [0, 1, 2, 3, 4]
);
#[cfg(feature = "v26_2")]
piston_replay!(
    replay_26_2,
    replay_file_26_2,
    modern::V26_2,
    ghast_physics::modern::piston::v26_2,
    ghast_data::v26_2,
    [0, 1, 2, 3, 4]
);
#[cfg(feature = "v26_3")]
piston_replay!(
    replay_26_3,
    replay_file_26_3,
    modern::V26_3,
    ghast_physics::modern::piston::v26_3,
    ghast_data::v26_3,
    [0, 4, 1, 2, 3]
);
#[cfg(feature = "v26_4")]
piston_replay!(
    replay_26_4,
    replay_file_26_4,
    modern::V26_4,
    ghast_physics::modern::piston::v26_4,
    ghast_data::v26_4,
    [0, 4, 1, 2, 3]
);
