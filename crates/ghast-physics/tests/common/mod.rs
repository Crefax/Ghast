//! Replays oracle golden vectors (format: `oracle/README.md`) against `ghast_physics::v1_8` and
//! compares every recorded field bit for bit.
#![allow(dead_code, unexpected_cfgs)]

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use flate2::read::MultiGzDecoder;
#[cfg(feature = "v1_8")]
use ghast_physics::v1_8::{self, Effects, MovementInput, PlayerState, SentState};
#[cfg(feature = "v1_8")]
use ghast_physics::{Abilities, Packets, TickInput};
use ghast_physics::{Keys, Packet};
use serde_json::{Value, json};

// `v1_12_2`: the ghast-client name of the feature (its engine replays include this module;
// `unexpected_cfgs` is allowed for that at the top).
#[cfg(feature = "v26_1")]
pub mod pistons26;
#[cfg(feature = "v26_1")]
pub mod projectiles26;
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
#[macro_use]
pub mod projectiles_legacy;
#[cfg(any(feature = "v1_12", feature = "v1_12_2"))]
pub mod v112;
#[cfg(feature = "v1_16_5")]
pub mod v116;
#[cfg(feature = "v26_1")]
pub mod v261;

/// Repository root (`crates/ghast-physics/../..`).
pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Line reader over a `.jsonl` or `.jsonl.gz` file.
pub fn open_lines(path: &Path) -> Box<dyn Iterator<Item = String>> {
    let f = File::open(path).unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
    let r: Box<dyn Read> = if path.extension().is_some_and(|e| e == "gz") {
        Box::new(MultiGzDecoder::new(f))
    } else {
        Box::new(f)
    };
    Box::new(
        BufReader::with_capacity(1 << 20, r)
            .lines()
            .map(|l| l.expect("read line")),
    )
}

/// One case: the scenario header and its tick records.
pub struct Case {
    pub header: Value,
    pub ticks: Vec<Value>,
}

/// Streams the cases of a golden file.
pub fn cases(path: &Path) -> impl Iterator<Item = Case> {
    let mut lines = open_lines(path).peekable();
    std::iter::from_fn(move || {
        let header: Value = loop {
            let l = lines.next()?;
            if l.trim().is_empty() {
                continue;
            }
            let v: Value = serde_json::from_str(&l).expect("json");
            assert_eq!(v["type"], "scenario", "expected a scenario line");
            break v;
        };
        let mut ticks = Vec::new();
        while let Some(l) = lines.peek() {
            if l.contains("\"type\":\"scenario\"") || l.contains("\"type\": \"scenario\"") {
                break;
            }
            let l = lines.next().unwrap();
            if l.trim().is_empty() {
                continue;
            }
            ticks.push(serde_json::from_str(&l).expect("json"));
        }
        Some(Case { header, ticks })
    })
}

pub fn f64_of(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v[1].as_str().expect("[dec, hex]"), 16).unwrap())
}

pub fn f32_of(v: &Value) -> f32 {
    f32::from_bits(u32::from_str_radix(v[1].as_str().expect("[dec, hex]"), 16).unwrap())
}

pub fn f3(v: &Value) -> [f64; 3] {
    [f64_of(&v[0]), f64_of(&v[1]), f64_of(&v[2])]
}

/// The knockback of a legacy `explosion` event (1.8.9, 1.12.2, 1.16.5): the packet's three floats
/// widened to double, as the client adds them to its velocity (what ghast-client's sim does).
pub fn explosion_f32(e: &Value) -> [f64; 3] {
    let k = &e["knockback"];
    [0, 1, 2].map(|i| f64::from(f32_of(&k[i])))
}

/// The local player's scoreboard name in the oracle.
pub const ORACLE_NAME: &str = "oracle";

/// The scoreboard name of an entity the 26.x oracle spawned (`Ext.scoreName`: its UUID
/// `UUID(0x656e74, id)` as a string).
pub fn modern_score_name(id: i64) -> String {
    let id = id as u64;
    format!(
        "00000000-0065-6e74-{:04x}-{:012x}",
        id >> 48,
        id & 0xffff_ffff_ffff
    )
}

/// The client scoreboard's teams as far as collision rules go (an independent model of
/// `EntityPredicates.canBePushedBy` / `EntitySelector.pushableBy` for the replays).
#[derive(Default)]
pub struct Teams {
    /// Team name -> collision rule.
    rules: std::collections::HashMap<String, String>,
    /// Scoreboard name -> team name.
    members: std::collections::HashMap<String, String>,
}

impl Teams {
    /// Applies a `team` event / setup entry.
    pub fn apply(&mut self, t: &Value) {
        let name = t["name"].as_str().unwrap().to_string();
        let mode = i(&t["mode"]);
        let members = t["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m.as_str().unwrap().to_string());
        match mode {
            0 => {
                self.rules
                    .entry(name.clone())
                    .or_insert_with(|| "always".into());
                if let Some(r) = t.get("rule").and_then(Value::as_str) {
                    self.rules.insert(name.clone(), r.into());
                }
                for m in members {
                    self.members.insert(m, name.clone());
                }
            }
            1 => {
                self.rules.remove(&name);
                self.members.retain(|_, v| *v != name);
            }
            2 => {
                if let Some(r) = t.get("rule").and_then(Value::as_str) {
                    self.rules.insert(name, r.into());
                }
            }
            3 => {
                for m in members {
                    self.members.insert(m, name.clone());
                }
            }
            4 => {
                for m in members {
                    if self.members.get(&m) == Some(&name) {
                        self.members.remove(&m);
                    }
                }
            }
            _ => panic!("team mode {mode}"),
        }
    }

    fn of(&self, who: &str) -> (Option<&str>, &str) {
        match self.members.get(who) {
            Some(t) => (
                Some(t.as_str()),
                self.rules.get(t).map_or("always", |r| r.as_str()),
            ),
            None => (None, "always"),
        }
    }

    /// `canBePushedBy(pusher)` for the local player `me`.
    pub fn may_push(&self, pusher: &str, me: &str) -> bool {
        let (own, own_rule) = self.of(pusher);
        if own_rule == "never" {
            return false;
        }
        let (theirs, their_rule) = self.of(me);
        if their_rule == "never" {
            return false;
        }
        let same = own.is_some() && own == theirs;
        if (own_rule == "pushOwnTeam" || their_rule == "pushOwnTeam") && same {
            return false;
        }
        (own_rule != "pushOtherTeams" && their_rule != "pushOtherTeams") || same
    }
}

pub fn b(v: &Value) -> bool {
    v.as_bool().expect("bool")
}

pub fn i(v: &Value) -> i32 {
    v.as_i64().expect("int") as i32
}

/// Encodes a float like the oracle: `[decimal, "hex"]` (only the hex is compared).
pub fn jf64(x: f64) -> Value {
    json!([null, format!("{:016x}", x.to_bits())])
}

pub fn jf32(x: f32) -> Value {
    json!([null, format!("{:08x}", x.to_bits())])
}

#[cfg(feature = "v1_8")]
/// Builds the case's world.
pub fn world_of(header: &Value) -> v1_8::MemoryWorld {
    let mut w = v1_8::memory_world();
    for r in header["loaded_chunks"].as_array().unwrap() {
        let r: Vec<i32> = r.as_array().unwrap().iter().map(i).collect();
        w.load_chunks(r[0], r[1], r[2], r[3]);
    }
    for f in header["fills"].as_array().unwrap() {
        let f: Vec<i32> = f.as_array().unwrap().iter().map(i).collect();
        let raw = ((f[6] as u16) << 4) | (f[7] as u16 & 15);
        w.fill_raw([f[0], f[1], f[2]], [f[3], f[4], f[5]], raw);
    }
    w
}

#[cfg(feature = "v1_8")]
/// The player state from the tick-0 record (plus header-only data: speed base, effects).
pub fn player_of(header: &Value, t0: &Value) -> PlayerState {
    let s = &t0["state"];
    let bb = &s["bb"];
    let mut p = PlayerState::new(f3(&s["pos"]), f32_of(&s["yaw"]), f32_of(&s["pitch"]));
    p.bb = ghast_physics::math::Aabb::new(
        f64_of(&bb[0]),
        f64_of(&bb[1]),
        f64_of(&bb[2]),
        f64_of(&bb[3]),
        f64_of(&bb[4]),
        f64_of(&bb[5]),
    );
    p.vel = f3(&s["vel"]);
    p.on_ground = b(&s["on_ground"]);
    p.horizontal_collision = b(&s["horizontal_collision"]);
    p.vertical_collision = b(&s["vertical_collision"]);
    p.velocity_dirty = b(&s["velocity_dirty"]);
    p.fall_distance = f32_of(&s["fall_distance"]);
    p.in_web = b(&s["in_web"]);
    p.touching_water = b(&s["touching_water"]);
    p.outside_world_border = b(&s["outside_world_border"]);
    p.sprinting = b(&s["sprinting"]);
    p.abilities = Abilities {
        invulnerable: b(&s["invulnerable"]),
        flying: b(&s["flying"]),
        allow_flying: b(&s["allow_flying"]),
        creative: b(&s["creative"]),
        fly_speed: f32_of(&s["fly_speed"]),
        walk_speed: f32_of(&s["walk_speed"]),
    };
    p.jump_cooldown = i(&s["jump_cooldown"]);
    p.jumping = b(&s["jumping"]);
    p.forward_speed = f32_of(&s["forward_speed"]);
    p.sideways_speed = f32_of(&s["sideways_speed"]);
    p.flying_speed = f32_of(&s["flying_speed"]);
    p.movement_speed = f32_of(&s["movement_speed"]);
    p.movement_speed_base = f64_of(&header["setup"]["movement_speed_base"]);
    if let Some(mods) = header["setup"]
        .get("speed_modifiers")
        .and_then(Value::as_array)
    {
        // The oracle gives modifier k the UUID (most 0x6f7261636c65, least k).
        for (k, m) in mods.iter().enumerate() {
            let uuid = (0x6f72_6163_6c65_u128 << 64) | k as u128;
            p.speed_modifiers
                .insert(uuid, f64_of(&m[0]), i(&m[1]) as u8);
        }
    }
    p.speed_modifiers.set_sprint(p.sprinting);
    p.spectator = header["setup"]["game_mode"] == "spectator";
    p.depth_strider = header["setup"]
        .get("depth_strider")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u8;
    p.fly_toggle_timer = i(&s["fly_toggle_timer"]);
    p.sprint_toggle_timer = i(&s["sprint_toggle_timer"]);
    p.sprinting_ticks_left = i(&s["sprinting_ticks_left"]);
    p.food_level = i(&s["food_level"]);
    p.ticks_alive = i(&s["ticks_alive"]);
    let inp = &s["input"];
    p.input = MovementInput {
        forward: f32_of(&inp["forward"]),
        sideways: f32_of(&inp["sideways"]),
        jump: b(&inp["jump"]),
        sneak: b(&inp["sneak"]),
    };
    let sent = &s["sent"];
    p.sent = SentState {
        pos: f3(&sent["pos"]),
        yaw: f32_of(&sent["yaw"]),
        pitch: f32_of(&sent["pitch"]),
        sprinting: b(&sent["sprinting"]),
        sneaking: b(&sent["sneaking"]),
        ticks_since_pos: i(&sent["ticks_since_pos"]),
    };
    let mut effects = Effects::default();
    for e in header["setup"]["effects"].as_array().unwrap() {
        match (i(&e[0]), i(&e[1])) {
            (8, amp) => effects.jump_boost = Some(amp),
            (15, _) => effects.blindness = true,
            (id, _) => panic!("effect {id} not modelled"),
        }
    }
    p.effects = effects;
    p
}

#[cfg(feature = "v1_8")]
/// The state in the oracle's record layout.
pub fn state_json(p: &PlayerState, w: &v1_8::MemoryWorld, using_item: bool) -> Value {
    let bb = p.bb;
    json!({
        "pos": [jf64(p.pos[0]), jf64(p.pos[1]), jf64(p.pos[2])],
        "bb": [jf64(bb.min_x), jf64(bb.min_y), jf64(bb.min_z), jf64(bb.max_x), jf64(bb.max_y), jf64(bb.max_z)],
        "vel": [jf64(p.vel[0]), jf64(p.vel[1]), jf64(p.vel[2])],
        "yaw": jf32(p.yaw),
        "pitch": jf32(p.pitch),
        "on_ground": p.on_ground,
        "horizontal_collision": p.horizontal_collision,
        "vertical_collision": p.vertical_collision,
        "colliding": p.colliding(),
        "velocity_dirty": p.velocity_dirty,
        "fall_distance": jf32(p.fall_distance),
        "in_web": p.in_web,
        "touching_water": p.touching_water,
        "touching_lava": v1_8::is_touching_lava(p, w),
        "climbing": v1_8::is_climbing(p, w),
        "sprinting": p.sprinting,
        "sneaking": p.sneaking(),
        "outside_world_border": p.outside_world_border,
        "no_clip": p.no_clip,
        "step_height": jf32(v1_8::STEP_HEIGHT),
        "flying": p.abilities.flying,
        "allow_flying": p.abilities.allow_flying,
        "creative": p.abilities.creative,
        "invulnerable": p.abilities.invulnerable,
        "fly_speed": jf32(p.abilities.fly_speed),
        "walk_speed": jf32(p.abilities.walk_speed),
        "jump_cooldown": p.jump_cooldown,
        "jumping": p.jumping,
        "forward_speed": jf32(p.forward_speed),
        "sideways_speed": jf32(p.sideways_speed),
        "flying_speed": jf32(p.flying_speed),
        "movement_speed": jf32(p.movement_speed),
        "movement_speed_attr": jf64(p.movement_speed_attr()),
        "fly_toggle_timer": p.fly_toggle_timer,
        "sprint_toggle_timer": p.sprint_toggle_timer,
        "sprinting_ticks_left": p.sprinting_ticks_left,
        "food_level": p.food_level,
        "ticks_alive": p.ticks_alive,
        "using_item": using_item,
        "input": {
            "forward": jf32(p.input.forward),
            "sideways": jf32(p.input.sideways),
            "jump": p.input.jump,
            "sneak": p.input.sneak,
        },
        "sent": {
            "pos": [jf64(p.sent.pos[0]), jf64(p.sent.pos[1]), jf64(p.sent.pos[2])],
            "yaw": jf32(p.sent.yaw),
            "pitch": jf32(p.sent.pitch),
            "sprinting": p.sent.sprinting,
            "sneaking": p.sent.sneaking,
            "ticks_since_pos": p.sent.ticks_since_pos,
        },
    })
}

fn action(id: i32, name: &str) -> Value {
    json!({"name": "entity_action", "action": id, "action_name": name})
}

/// A packet in the oracle's record layout.
pub fn packet_json(p: &Packet) -> Value {
    match *p {
        Packet::StartSneaking => action(0, "start_sneaking"),
        Packet::StopSneaking => action(1, "stop_sneaking"),
        Packet::StartSprinting => action(3, "start_sprinting"),
        Packet::StopSprinting => action(4, "stop_sprinting"),
        // 1.9+ (1.12.2 numbering).
        Packet::StartFallFlying => action(8, "start_fall_flying"),
        Packet::StartRidingJump { strength } => {
            json!({"name": "entity_action", "action": 5, "action_name": "riding_jump", "jump_boost": strength})
        }
        Packet::Abilities(a) => json!({
            "name": "abilities", "invulnerable": a.invulnerable, "flying": a.flying,
            "allow_flying": a.allow_flying, "creative": a.creative,
            "fly_speed": jf32(a.fly_speed), "walk_speed": jf32(a.walk_speed),
        }),
        Packet::Flying { on_ground } => json!({"name": "flying", "on_ground": on_ground}),
        Packet::Position { x, y, z, on_ground } => json!({
            "name": "position", "pos": [jf64(x), jf64(y), jf64(z)], "on_ground": on_ground,
        }),
        Packet::Look {
            yaw,
            pitch,
            on_ground,
        } => {
            json!({"name": "look", "yaw": jf32(yaw), "pitch": jf32(pitch), "on_ground": on_ground})
        }
        Packet::PositionLook {
            x,
            y,
            z,
            yaw,
            pitch,
            on_ground,
        } => json!({
            "name": "position_look", "pos": [jf64(x), jf64(y), jf64(z)],
            "yaw": jf32(yaw), "pitch": jf32(pitch), "on_ground": on_ground,
        }),
        Packet::SteerVehicle {
            sideways,
            forward,
            jump,
            sneak,
        } => json!({
            "name": "steer_vehicle", "sideways": jf32(sideways), "forward": jf32(forward),
            "jump": jump, "sneak": sneak,
        }),
        other => unimplemented!("{other:?}"),
    }
}

/// Held keys and the "use" (right mouse) key of a tick record.
pub fn keys_of(s: &str) -> (Keys, bool) {
    let mut k = Keys::NONE;
    let mut using = false;
    for name in s.split(',').filter(|n| !n.is_empty()) {
        match name {
            "forward" => k.forward = true,
            "back" => k.back = true,
            "left" => k.left = true,
            "right" => k.right = true,
            "jump" => k.jump = true,
            "sneak" => k.sneak = true,
            "sprint" => k.sprint = true,
            "use" => using = true,
            other => panic!("unknown key {other}"),
        }
    }
    (k, using)
}

/// Compares `actual` against `expected`; floats compare by their hex bits. Returns the path and
/// both values of the first difference.
pub fn diff(path: &str, expected: &Value, actual: &Value) -> Option<(String, String, String)> {
    let is_float = |v: &Value| {
        v.as_array().is_some_and(|a| {
            a.len() == 2 && a[1].is_string() && (a[0].is_number() || a[0].is_null())
        })
    };
    if is_float(expected) {
        let e = expected[1].as_str().unwrap();
        let a = actual.get(1).and_then(Value::as_str).unwrap_or("<missing>");
        if e != a {
            return Some((path.to_string(), describe(e), describe(a)));
        }
        return None;
    }
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            for (k, ev) in e {
                let av = a.get(k).unwrap_or(&Value::Null);
                if let Some(d) = diff(&format!("{path}.{k}"), ev, av) {
                    return Some(d);
                }
            }
            None
        }
        (Value::Array(e), Value::Array(a)) => {
            if e.len() != a.len() {
                return Some((
                    format!("{path}.len"),
                    format!("{} {expected}", e.len()),
                    format!("{} {actual}", a.len()),
                ));
            }
            e.iter()
                .zip(a)
                .enumerate()
                .find_map(|(n, (ev, av))| diff(&format!("{path}[{n}]"), ev, av))
        }
        _ if expected == actual => None,
        _ => Some((path.to_string(), expected.to_string(), actual.to_string())),
    }
}

/// Hex bits plus the decimal value they encode.
pub fn describe(hex: &str) -> String {
    match hex.len() {
        16 => format!(
            "{hex} ({:?})",
            f64::from_bits(u64::from_str_radix(hex, 16).unwrap())
        ),
        8 => format!(
            "{hex} ({:?})",
            f32::from_bits(u32::from_str_radix(hex, 16).unwrap())
        ),
        _ => hex.to_string(),
    }
}

/// The first difference of a case replay.
pub struct Mismatch {
    pub case: String,
    pub tick: i64,
    pub field: String,
    pub expected: String,
    pub actual: String,
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} tick {}: {}\n    expected {}\n    actual   {}",
            self.case, self.tick, self.field, self.expected, self.actual
        )
    }
}

/// Packet names ghast-physics produces.
pub const MOVEMENT_PACKETS: [&str; 6] = [
    "entity_action",
    "abilities",
    "flying",
    "position",
    "look",
    "position_look",
];

/// The JVM's `Math.sin` / `Math.cos` of one 1.8.9 boat tick (the record's `jvm`): the
/// rider-input angle and the seat angle with the values the oracle's JVM computed.
#[cfg(feature = "v1_8")]
struct JvmTrig(Vec<(u64, f64, f64)>);

#[cfg(feature = "v1_8")]
impl JvmTrig {
    /// `GHAST_STD_TRIG=1`: the platform's functions instead (what the client crate computes).
    fn of(rec: &Value) -> JvmTrig {
        let mut v = Vec::new();
        if std::env::var_os("GHAST_STD_TRIG").is_some() {
            return JvmTrig(v);
        }
        if let Some(j) = rec.get("jvm") {
            if j.get("in_arg").is_some() {
                let a = f64::from(f32_of(&j["in_arg"]));
                v.push((a.to_bits(), f64_of(&j["in_sin"]), f64_of(&j["in_cos"])));
            }
            v.push((
                f64_of(&j["seat_arg"]).to_bits(),
                f64_of(&j["seat_sin"]),
                f64_of(&j["seat_cos"]),
            ));
        }
        JvmTrig(v)
    }
    fn find(&self, x: f64) -> Option<&(u64, f64, f64)> {
        self.0.iter().find(|e| e.0 == x.to_bits())
    }
}

#[cfg(feature = "v1_8")]
impl v1_8::JavaTrig for JvmTrig {
    fn sin(&self, x: f64) -> f64 {
        self.find(x).map_or_else(|| x.sin(), |e| e.1)
    }
    fn cos(&self, x: f64) -> f64 {
        self.find(x).map_or_else(|| x.cos(), |e| e.2)
    }
}

#[cfg(feature = "v1_8")]
/// Replays one case. Returns the number of ticks compared or the first mismatch.
pub fn replay(case: &Case) -> Result<usize, Mismatch> {
    let name = case.header["name"].as_str().unwrap_or("?").to_string();
    let mut world = world_of(&case.header);
    // Riding cases (`setup.ext.boat`): the boat the server spawned at setup.
    let mut boat = case.header["setup"]
        .get("ext")
        .and_then(|x| x.get("boat"))
        .map(|bt| {
            let pos = f3(&bt["pos"]);
            let fixed = pos.map(|v| (v * 32.0).floor() as i32);
            let yaw = (f32_of(&bt["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
            v1_8::Boat::spawned(fixed, yaw, 0)
        });
    let mut riding = false;
    // Riding cases with `setup.ext.boat.minecart`: the vehicle is a minecart.
    let mut cart = case.header["setup"]
        .get("ext")
        .and_then(|x| x.get("boat"))
        .filter(|bt| bt.get("minecart").and_then(Value::as_bool) == Some(true))
        .map(|bt| {
            let fixed = f3(&bt["pos"]).map(|v| (v * 32.0).floor() as i32);
            let yaw = (f32_of(&bt["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
            v1_8::Minecart::spawned(fixed, yaw, 0)
        });
    if cart.is_some() {
        boat = None;
    }
    // Living mount cases (`setup.ext.mount`): the mob the server spawned at setup.
    let mut mount = case.header["setup"]
        .get("ext")
        .and_then(|x| x.get("mount"))
        .map(|m| {
            let kind = if m["kind"] == "pig" {
                v1_8::MountKind::Pig
            } else {
                v1_8::MountKind::Horse
            };
            let fixed = f3(&m["pos"]).map(|v| (v * 32.0).floor() as i32);
            let byte = |k: &str| (f32_of(&m[k]) * 256.0 / 360.0).floor() as i32 as i8;
            let mut mt = v1_8::Mount::spawned(kind, fixed, byte("yaw"), 0, byte("head_yaw"));
            mt.set_flags(i(&m["flags"]));
            mt
        });
    let mut bar = v1_8::JumpBar::default();
    let t0 = &case.ticks[0];
    assert_eq!(t0["t"], 0);
    let mut p = player_of(&case.header, t0);
    // Piston cases (`setup.ext.pistons`): moving blocks, the watched region's blocks.
    let watch: Option<Vec<i32>> = case.header["setup"]
        .get("ext")
        .and_then(|x| x.get("pistons"))
        .map(|x| x["watch"].as_array().unwrap().iter().map(i).collect());
    let mut pistons = v1_8::Pistons::new();
    let mut edits = v1_8::Edits::new();
    let mut snapshot = watch.as_ref().map(|w| watch_snapshot(&world, w));
    let mm = |tick: i64, (field, expected, actual): (String, String, String)| Mismatch {
        case: name.clone(),
        tick,
        field,
        expected,
        actual,
    };
    // The tick-0 record itself must round-trip (checks the initialisation).
    if let Some(d) = diff("state", &t0["state"], &state_json(&p, &world, false)) {
        return Err(mm(0, d));
    }
    let mut out = Packets::new();
    for rec in &case.ticks[1..] {
        let t = rec["t"].as_i64().unwrap();
        let input = &rec["input"];
        out.clear();
        let mut sent: Vec<Value> = Vec::new();
        if let Some(events) = input.get("events").and_then(Value::as_array) {
            for e in events {
                match e["type"].as_str().unwrap() {
                    "velocity" => p.apply_velocity_packet(i(&e["x"]), i(&e["y"]), i(&e["z"])),
                    "explosion" => {
                        let k = explosion_f32(e);
                        for (v, k) in p.vel.iter_mut().zip(k) {
                            *v += k;
                        }
                    }
                    "teleport" => {
                        let reply = p.apply_teleport(
                            f3(&e["pos"]),
                            f32_of(&e["yaw"]),
                            f32_of(&e["pitch"]),
                            [false; 5],
                        );
                        sent.push(packet_json(&reply));
                    }
                    "abilities" => p.apply_abilities(Abilities {
                        invulnerable: b(&e["invulnerable"]),
                        flying: b(&e["flying"]),
                        allow_flying: b(&e["allow_flying"]),
                        creative: b(&e["creative"]),
                        fly_speed: f32_of(&e["fly_speed"]),
                        walk_speed: f32_of(&e["walk_speed"]),
                    }),
                    "ride" => {
                        riding =
                            b(&e["on"]) && (boat.is_some() || cart.is_some() || mount.is_some());
                    }
                    "mount_teleport" => mount.as_mut().expect("mount").server_teleport(
                        [i(&e["x"]), i(&e["y"]), i(&e["z"])],
                        i(&e["yaw"]) as i8,
                        i(&e["pitch"]) as i8,
                        b(&e["on_ground"]),
                    ),
                    "mount_move" | "mount_move_look" | "mount_look" | "mount_idle" => {
                        let ty = e["type"].as_str().unwrap();
                        let d = if matches!(ty, "mount_move" | "mount_move_look") {
                            [i(&e["dx"]) as i8, i(&e["dy"]) as i8, i(&e["dz"]) as i8]
                        } else {
                            [0; 3]
                        };
                        let rot = matches!(ty, "mount_move_look" | "mount_look")
                            .then(|| (i(&e["yaw"]) as i8, i(&e["pitch"]) as i8));
                        let ground = ty != "mount_idle" && b(&e["on_ground"]);
                        mount.as_mut().expect("mount").server_update(d, rot, ground);
                    }
                    "mount_head_yaw" => mount
                        .as_mut()
                        .expect("mount")
                        .server_head_yaw(i(&e["yaw"]) as i8),
                    // A living mob's client motion does not move it.
                    "mount_velocity" => {}
                    "mount_flags" => mount.as_mut().expect("mount").set_flags(i(&e["flags"])),
                    "boat_teleport" if cart.is_some() => {
                        cart.as_mut().unwrap().server_teleport(
                            [i(&e["x"]), i(&e["y"]), i(&e["z"])],
                            i(&e["yaw"]) as i8,
                            i(&e["pitch"]) as i8,
                        );
                    }
                    "boat_move" if cart.is_some() => {
                        cart.as_mut().unwrap().server_update(
                            [i(&e["dx"]) as i8, i(&e["dy"]) as i8, i(&e["dz"]) as i8],
                            None,
                        );
                    }
                    // A minecart's client motion does not move it.
                    "boat_velocity" if cart.is_some() => {}
                    "boat_teleport" => {
                        let bt = boat.as_mut().expect("boat");
                        bt.server_teleport(
                            [i(&e["x"]), i(&e["y"]), i(&e["z"])],
                            i(&e["yaw"]) as i8,
                            i(&e["pitch"]) as i8,
                            b(&e["on_ground"]),
                        );
                    }
                    "boat_move" => {
                        let bt = boat.as_mut().expect("boat");
                        bt.server_move(
                            [i(&e["dx"]) as i8, i(&e["dy"]) as i8, i(&e["dz"]) as i8],
                            b(&e["on_ground"]),
                        );
                    }
                    "boat_velocity" => {
                        let bt = boat.as_mut().expect("boat");
                        let c = |k: &str| f64::from(i(&e[k])) / 8000.0;
                        bt.server_velocity([c("x"), c("y"), c("z")]);
                    }
                    "block_action" => {
                        let q = &e["pos"];
                        edits.clear();
                        pistons.block_event(
                            &world,
                            [i(&q[0]), i(&q[1]), i(&q[2])],
                            i(&e["block"]) as u8,
                            i(&e["action"]) as u8,
                            i(&e["data"]) as u8,
                            &mut edits,
                        );
                        for &([x, y, z], st) in &edits {
                            world.set_raw(x, y, z, st.raw());
                        }
                    }
                    "block_change" => {
                        let q = &e["pos"];
                        let (x, y, z) = (i(&q[0]), i(&q[1]), i(&q[2]));
                        let old = ghast_physics::BlockView::block(&world, x, y, z);
                        let new = v1_8::BlockState::from_raw_vanilla(i(&e["raw"]) as u16);
                        world.set_raw(x, y, z, new.raw());
                        pistons.block_changed([x, y, z], old, new);
                    }
                    other => panic!("unknown event {other}"),
                }
            }
        }
        let (keys, using_item) = keys_of(input["keys"].as_str().unwrap());
        let ti = TickInput {
            keys,
            yaw: f32_of(&input["yaw"]),
            pitch: f32_of(&input["pitch"]),
            using_item,
        };
        // The oracle's harness never settles anvil / chest bounds.
        let options =
            v1_8::Options::default().with_history_shapes(v1_8::HistoryShapes::Constructor);
        if let Some(m) = mount.as_mut() {
            if riding {
                v1_8::tick_mount(&mut p, m, &mut bar, &ti, &world, &options, &mut out);
            } else {
                // The mob ticks in the world without its rider; the player walks.
                m.tick(None);
                bar.idle();
                v1_8::tick_with(&mut p, &ti, &world, &options, &mut out);
            }
        } else if let (Some(c), true) = (cart.as_mut(), riding) {
            v1_8::tick_minecart(&mut p, c, &ti, &world, &options, &mut out);
        } else {
            match boat.as_mut() {
                Some(bt) if riding => {
                    let trig = JvmTrig::of(rec);
                    if !v1_8::tick_boat_with(&mut p, bt, &ti, &world, &options, &trig, &mut out) {
                        riding = false;
                    }
                    for &[x, y, z] in bt.broken_blocks() {
                        world.set_raw(x, y, z, 0);
                    }
                }
                _ if watch.is_some() => {
                    // Not modelled: a moving block whose box comes from untracked bounds near
                    // the player. The case ends there.
                    if pistons.untracked_near(&p.bb) {
                        eprintln!("{name}: ends at tick {t} (an untracked moving box nearby)");
                        return Ok((t - 1) as usize);
                    }
                    // The crosshair ray before the world tick (head yaw = last tick's yaw).
                    let eye_h = if p.input.sneak {
                        1.62f32 - 0.08
                    } else {
                        1.62f32
                    };
                    let eye = [p.pos[0], p.pos[1] + f64::from(eye_h), p.pos[2]];
                    let look = ghast_physics::pick::legacy::look_vector(p.yaw, ti.pitch);
                    let reach = if case.header["setup"]["game_mode"] == "creative" {
                        f64::from(5.0f32)
                    } else {
                        f64::from(4.5f32)
                    };
                    pistons.crosshair(&world, eye, look, reach);
                    edits.clear();
                    v1_8::tick_with_pistons(
                        &mut p,
                        &ti,
                        &world,
                        &options,
                        &mut pistons,
                        &mut out,
                        &mut edits,
                    );
                    for &([x, y, z], st) in &edits {
                        world.set_raw(x, y, z, st.raw());
                    }
                    // Not modelled: a moving box from shared bounds not yet known met a
                    // query or an entity. The case ends there.
                    if pistons.take_unmodelled() {
                        eprintln!("{name}: ends at tick {t} (unknown moving bounds)");
                        return Ok((t - 1) as usize);
                    }
                }
                // A boat the player does not ride is solid for it (the case never moves it:
                // its spawn box, checked against the record below).
                Some(bt) => {
                    v1_8::tick_in(&mut p, &ti, &world, &options, &[bt.bb], &mut out);
                }
                _ => v1_8::tick_with(&mut p, &ti, &world, &options, &mut out),
            }
        }
        sent.extend(out.as_slice().iter().map(packet_json));
        if let Some(d) = diff("state", &rec["state"], &state_json(&p, &world, using_item)) {
            return Err(mm(t, d));
        }
        if let (Some(want), Some(w)) = (rec.get("pistons"), watch.as_ref()) {
            let moving: Vec<Value> = pistons
                .iter()
                .map(|m| {
                    json!({
                        "pos": m.pos,
                        "pushed": m.pushed.raw(),
                        "facing": m.facing,
                        "extending": m.extending,
                        "source": m.source,
                        "progress": jf32(m.progress),
                        "last_progress": jf32(m.last_progress),
                    })
                })
                .collect();
            let now = watch_snapshot(&world, w);
            let prev = snapshot.replace(now.clone()).unwrap();
            let mut changes = Vec::new();
            let mut k = 0;
            for x in w[0]..=w[3] {
                for y in w[1]..=w[4] {
                    for z in w[2]..=w[5] {
                        if now[k] != prev[k] {
                            changes.push(json!([x, y, z, now[k]]));
                        }
                        k += 1;
                    }
                }
            }
            let hb = pistons.head_bounds();
            let got = json!({
                "moving": moving,
                "changes": changes,
                "ray_head_yaw": want["ray_head_yaw"],
                "head_bounds": hb.map(jf64),
            });
            if let Some(d) = diff("pistons", want, &got) {
                return Err(mm(t, d));
            }
        }
        if let (Some(want), Some(m)) = (rec.get("vehicle"), &mount) {
            let got = json!({
                "pos": [jf64(m.pos[0]), jf64(m.pos[1]), jf64(m.pos[2])],
                "yaw": jf32(m.yaw),
                "pitch": jf32(m.pitch),
                "head_yaw": jf32(m.head_yaw),
                "body_yaw": jf32(m.body_yaw),
                "on_ground": m.on_ground,
                "lerp_steps": m.interpolation_steps(),
                "saddled": m.saddled,
                "riding": riding,
            });
            let want = json!({
                "pos": want["pos"], "yaw": want["yaw"], "pitch": want["pitch"],
                "head_yaw": want["head_yaw"], "body_yaw": want["body_yaw"],
                "on_ground": want["on_ground"], "lerp_steps": want["lerp_steps"],
                "saddled": want["saddled"], "riding": want["riding"],
            });
            if let Some(d) = diff("vehicle", &want, &got) {
                return Err(mm(t, d));
            }
            if let Some(r) = rec["vehicle"].get("rearing")
                && let Some(d) = diff("vehicle.rearing", r, &jf32(m.rearing_progress()))
            {
                return Err(mm(t, d));
            }
            let got_bb = m.bounding_box();
            let bb = json!([
                jf64(got_bb.min_x),
                jf64(got_bb.min_y),
                jf64(got_bb.min_z),
                jf64(got_bb.max_x),
                jf64(got_bb.max_y),
                jf64(got_bb.max_z)
            ]);
            if let Some(d) = diff("vehicle.bb", &rec["vehicle"]["bb"], &bb) {
                return Err(mm(t, d));
            }
        }
        if let (Some(want), true) = (rec.get("jump_bar"), mount.is_some()) {
            let got = json!({"counter": bar.counter, "strength": jf32(bar.strength)});
            if let Some(d) = diff("jump_bar", want, &got) {
                return Err(mm(t, d));
            }
        }
        if let (Some(want), Some(c), true) = (rec.get("vehicle"), &cart, riding) {
            let got = json!({
                "pos": [jf64(c.pos[0]), jf64(c.pos[1]), jf64(c.pos[2])],
                "yaw": jf32(c.yaw),
                "pitch": jf32(c.pitch),
                "lerp_steps": c.interpolation_steps(),
            });
            let want = json!({
                "pos": want["pos"], "yaw": want["yaw"], "pitch": want["pitch"],
                "lerp_steps": want["lerp_steps"],
            });
            if let Some(d) = diff("vehicle", &want, &got) {
                return Err(mm(t, d));
            }
        }
        if let (Some(want), Some(bt), false, None) = (rec.get("vehicle"), &boat, riding, &watch)
            && !case.ticks.iter().any(|r| {
                r["input"]["events"]
                    .as_array()
                    .is_some_and(|e| e.iter().any(|e| e["type"] == "ride"))
            })
        {
            // The boat beside the walking player stays where it spawned.
            let bb = json!([
                jf64(bt.bb.min_x),
                jf64(bt.bb.min_y),
                jf64(bt.bb.min_z),
                jf64(bt.bb.max_x),
                jf64(bt.bb.max_y),
                jf64(bt.bb.max_z)
            ]);
            if let Some(d) = diff("vehicle.bb", &want["bb"], &bb) {
                return Err(mm(t, d));
            }
        }
        if let (Some(want), Some(bt), true) = (rec.get("vehicle"), &boat, riding) {
            let got = json!({
                "pos": [jf64(bt.pos[0]), jf64(bt.pos[1]), jf64(bt.pos[2])],
                "vel": [jf64(bt.vel[0]), jf64(bt.vel[1]), jf64(bt.vel[2])],
                "yaw": jf32(bt.yaw),
                "pitch": jf32(bt.pitch),
                "on_ground": bt.on_ground,
                "horizontal_collision": bt.horizontal_collision,
                "fall_distance": jf32(bt.fall_distance),
                "speed": jf64(bt.speed()),
            });
            let want = json!({
                "pos": want["pos"], "vel": want["vel"], "yaw": want["yaw"], "pitch": want["pitch"],
                "on_ground": want["on_ground"],
                "horizontal_collision": want["horizontal_collision"],
                "fall_distance": want["fall_distance"], "speed": want["speed"],
            });
            if let Some(d) = diff("vehicle", &want, &got) {
                return Err(mm(t, d));
            }
        }
        // Item-use packets (block_place / release) are interactions the client crate sends
        // before the movement; ghast-physics only produces movement-related packets.
        let expected: Vec<Value> = rec["packets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| {
                let n = p["name"].as_str().unwrap_or("");
                MOVEMENT_PACKETS.contains(&n) || n == "steer_vehicle"
            })
            .cloned()
            .collect();
        if let Some(d) = diff("packets", &Value::Array(expected), &Value::Array(sent)) {
            return Err(mm(t, d));
        }
    }
    Ok(case.ticks.len() - 1)
}

#[cfg(feature = "v1_8")]
/// Raw states of the watched region in the oracle's order (x, then y, then z).
fn watch_snapshot(world: &v1_8::MemoryWorld, w: &[i32]) -> Vec<u16> {
    use ghast_physics::BlockView;
    let mut v = Vec::new();
    for x in w[0]..=w[3] {
        for y in w[1]..=w[4] {
            for z in w[2]..=w[5] {
                v.push(world.block(x, y, z).raw());
            }
        }
    }
    v
}

/// Result of replaying a file.
#[derive(Default)]
pub struct Summary {
    pub cases: usize,
    pub ticks: usize,
    pub failures: Vec<Mismatch>,
}

#[cfg(feature = "v1_8")]
/// Replays every case of a file.
pub fn replay_file(path: &Path) -> Summary {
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
