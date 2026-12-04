//! Replay of the legacy projectile goldens (`projectiles.jsonl.gz` of 1.8.9, 1.12.2 and 1.16.5,
//! oracle `Projectiles.java` of each legacy source set): one entity per case (thrown items,
//! arrows, hurting projectiles, the fishing bobber, item entities, experience orbs, primed TNT,
//! falling blocks), ticked as the server or a client; every recorded field of every tick is
//! compared bit for bit, including the block hit of the tick (`clip`).
//!
//! The three versions share the record format (see `oracle/README.md`, "Legacy projectiles"), so
//! one macro writes the replay for each version module.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::Mismatch;

/// Totals of a replayed file.
#[derive(Default)]
pub struct ProjSummary {
    pub cases: usize,
    /// Entity ticks compared.
    pub ticks: usize,
    /// Per kind and side: cases, ticks.
    pub by_kind: BTreeMap<String, (usize, usize)>,
    pub failures: Vec<Mismatch>,
}

pub fn hex(x: f64) -> Value {
    json!(format!("{:016x}", x.to_bits()))
}

pub fn hex3(v: [f64; 3]) -> Value {
    json!([hex(v[0]), hex(v[1]), hex(v[2])])
}

/// A `[hex, hex, hex]` double triple (the tick records' encoding).
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
pub fn unhex3(v: &Value) -> [f64; 3] {
    let h = |k: usize| f64::from_bits(u64::from_str_radix(v[k].as_str().unwrap(), 16).unwrap());
    [h(0), h(1), h(2)]
}

/// A hex float.
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
pub fn unhex32(v: &Value) -> f32 {
    f32::from_bits(u32::from_str_radix(v.as_str().unwrap(), 16).unwrap())
}

pub fn hex32(x: f32) -> Value {
    json!(format!("{:08x}", x.to_bits()))
}

/// Compares one tick's record with the expected one: every expected key (but `tick`, and `rot`
/// of drops, which keep their spawn rotation), and no `clip` where none is expected. The server
/// removal tick of a large fireball includes the push of its own explosion: only `removed` is
/// compared there.
pub fn compare(
    case: &str,
    tick: i64,
    exp: &Value,
    actual: &serde_json::Map<String, Value>,
    drop: bool,
    only_removed: bool,
) -> Result<(), Mismatch> {
    let mm = |field: String, expected: String, actual: String| Mismatch {
        case: case.to_string(),
        tick,
        field,
        expected,
        actual,
    };
    for (key, ev) in exp.as_object().unwrap() {
        if key == "tick" || key == "pre" || key == "rot" && drop || only_removed && key != "removed"
        {
            continue;
        }
        let av = actual.get(key).cloned().unwrap_or(Value::Null);
        if &av != ev {
            return Err(mm(key.clone(), ev.to_string(), av.to_string()));
        }
    }
    if exp.get("clip").is_none() && actual.get("clip").is_some() && !only_removed {
        return Err(mm("clip".into(), "none".into(), actual["clip"].to_string()));
    }
    Ok(())
}

/// Writes `replay_case`, `replay_file` for one version module (`$v`: `v1_8`, `v1_12`,
/// `v1_16_5`), its world builder and its falling-block state decoder.
macro_rules! legacy_replay {
    ($v:ident, $world:path, $block:expr, $inside:expr, $extra:expr) => {
        legacy_replay!(
            $v,
            $world,
            $block,
            $inside,
            $extra,
            |_: &mut Projectile, _: &Value, _: Option<&Value>| {}
        );
    };
    // `$fish`: the fishing extras (`fishing.jsonl.gz`): called with the header's entity before
    // the first tick (pre `None`) and with each tick's `pre` object before that tick.
    ($v:ident, $world:path, $block:expr, $inside:expr, $extra:expr, $fish:expr) => {
        use std::path::Path;

        use ghast_physics::$v::Side;
        use ghast_physics::$v::drop::{Drop, DropKind, tick_drop};
        use ghast_physics::$v::projectile::{
            Projectile, ProjectileHit, ProjectileKind, tick_projectile,
        };
        use serde_json::{Map, Value, json};

        use super::super::{Case, Mismatch, b, cases, f3, f32_of, f64_of, i};
        use super::{ProjSummary, compare, hex3, hex32};

        fn clip_json(h: &ProjectileHit) -> Value {
            let mut m = Map::new();
            m.insert("pos".into(), json!([h.pos[0], h.pos[1], h.pos[2]]));
            m.insert("face".into(), json!(h.face.name()));
            m.insert("loc".into(), hex3(h.location));
            if $inside {
                m.insert("inside".into(), json!(h.inside));
            }
            Value::Object(m)
        }

        enum Ent {
            P(Projectile),
            D(Drop),
        }

        /// Replays one case: `Ok(ticks compared)`.
        pub fn replay_case(case: &Case) -> Result<usize, Mismatch> {
            let name = case.header["name"].as_str().unwrap_or("?").to_string();
            let world = $world(&case.header);
            let e = &case.header["entity"];
            let kind = e["kind"].as_str().unwrap();
            let side = if e["side"] == "server" {
                Side::Server
            } else {
                Side::Client
            };
            let pos = f3(&e["pos"]);
            let vel = f3(&e["vel"]);
            let seed = e["random_seed"].as_i64().unwrap();
            let no_gravity = e
                .get("no_gravity")
                .is_some_and(|g| g.as_bool() == Some(true));
            let fall = f64_of(&e["fall_distance"]) as f32;
            let (pk, tipped) = if kind == "tipped_arrow" {
                (Some(ProjectileKind::Arrow), true)
            } else {
                (ProjectileKind::from_entity_name(kind), false)
            };
            let mut ent = if let Some(k) = pk {
                let mut p = Projectile::new(k, pos, vel)
                    .with_rotation(f32_of(&e["yaw"]), f32_of(&e["pitch"]))
                    .with_random_seed(seed)
                    .with_on_ground(b(&e["on_ground"]))
                    .with_fall_distance(fall)
                    .with_no_gravity(no_gravity)
                    .with_tipped(tipped);
                if let Some(pw) = e.get("power") {
                    p = p.with_power(f3(pw));
                }
                if let Some(d) = e.get("dangerous") {
                    p = p.with_dangerous(b(d));
                }
                if e.get("owner").is_some_and(|o| o.as_bool() == Some(true)) {
                    p = p.with_owner(Some(f3(&e["owner_pos"])), true);
                }
                ($fish)(&mut p, e, None);
                Ent::P(p)
            } else {
                let k = DropKind::from_entity_name(kind).unwrap_or_else(|| panic!("kind {kind}"));
                let mut d = Drop::new(k, pos, vel)
                    .with_id(i(&e["id"]))
                    .with_random_seed(seed)
                    .with_on_ground(b(&e["on_ground"]))
                    .with_fall_distance(fall)
                    .with_no_gravity(no_gravity);
                if let Some(f) = e.get("fuse") {
                    d = d.with_fuse(i(f));
                }
                if let Some(f) = e.get("fire_immune") {
                    d = d.with_fire_immune(b(f));
                }
                if let Some(bl) = e.get("block") {
                    d = d.with_block(($block)(bl));
                }
                Ent::D(d)
            };
            let size = [f32_of(&e["size"][0]), f32_of(&e["size"][1])];
            let dims = match &ent {
                Ent::P(p) => p.kind().dimensions(),
                Ent::D(d) => d.kind().dimensions(),
            };
            if [dims.0, dims.1] != size {
                return Err(Mismatch {
                    case: name,
                    tick: 0,
                    field: "size".into(),
                    expected: format!("{size:?}"),
                    actual: format!("{dims:?}"),
                });
            }
            let large_server = kind == "fireball" && side == Side::Server;
            let mut n = 0;
            for (k, rec) in case.ticks.iter().enumerate() {
                let tick = rec["tick"].as_i64().unwrap();
                if let (Some(pre), Ent::P(p)) = (rec.get("pre"), &mut ent) {
                    ($fish)(p, e, Some(pre));
                }
                let hit = if k == 0 {
                    None
                } else {
                    match &mut ent {
                        Ent::P(p) => tick_projectile(p, side, &world),
                        Ent::D(d) => {
                            tick_drop(d, side, &world);
                            d.last_hit()
                        }
                    }
                };
                let actual = record(&ent, hit.as_ref());
                let only_removed = large_server && rec["removed"] == true;
                if std::env::var("PROJ_CASE").is_ok_and(|c| c == name) {
                    eprintln!(
                        "tick {tick}\n  exp {rec}\n  act {}",
                        Value::Object(actual.clone())
                    );
                }
                compare(
                    &name,
                    tick,
                    rec,
                    &actual,
                    matches!(ent, Ent::D(_)),
                    only_removed,
                )?;
                n += 1;
            }
            Ok(n)
        }

        fn record(ent: &Ent, hit: Option<&ProjectileHit>) -> Map<String, Value> {
            let mut m = Map::new();
            match ent {
                Ent::P(p) => {
                    m.insert("pos".into(), hex3(p.pos()));
                    m.insert("vel".into(), hex3(p.vel()));
                    m.insert("rot".into(), json!([hex32(p.yaw()), hex32(p.pitch())]));
                    m.insert("ground".into(), json!(p.on_ground()));
                    m.insert("water".into(), json!(p.in_water()));
                    m.insert("removed".into(), json!(p.removed()));
                    if let Some(h) = hit {
                        m.insert("clip".into(), clip_json(h));
                    }
                    match p.kind() {
                        ProjectileKind::FishingBobber => {
                            m.insert("life".into(), json!(p.life()));
                            m.insert("in_ground".into(), json!(p.in_ground()));
                            m.insert("fall".into(), hex32(p.fall_distance()));
                            m.insert("hcol".into(), json!(p.horizontal_collision()));
                            m.insert("vcol".into(), json!(p.vertical_collision()));
                        }
                        k if matches!(k.entity_name(), "arrow" | "spectral_arrow" | "trident") => {
                            m.insert("in_ground".into(), json!(p.in_ground()));
                            m.insert("life".into(), json!(p.life()));
                        }
                        _ => {}
                    }
                    // The version's own fields (bobber state, arrow in-ground time).
                    ($extra)(p, &mut m);
                }
                Ent::D(d) => {
                    m.insert("pos".into(), hex3(d.pos()));
                    m.insert("vel".into(), hex3(d.vel()));
                    m.insert("ground".into(), json!(d.on_ground()));
                    m.insert("water".into(), json!(d.in_water()));
                    m.insert("removed".into(), json!(d.removed()));
                    if let Some(h) = hit {
                        m.insert("clip".into(), clip_json(h));
                    }
                    m.insert("fall".into(), hex32(d.fall_distance()));
                    m.insert("hcol".into(), json!(d.horizontal_collision()));
                    m.insert("vcol".into(), json!(d.vertical_collision()));
                    match d.kind() {
                        DropKind::Item => {
                            m.insert("age".into(), json!(d.age()));
                            m.insert("no_physics".into(), json!(d.no_physics()));
                        }
                        DropKind::ExperienceOrb => {
                            m.insert("age".into(), json!(d.age()));
                        }
                        DropKind::PrimedTnt => {
                            m.insert("fuse".into(), json!(d.fuse()));
                        }
                        DropKind::FallingBlock => {
                            m.insert("time".into(), json!(d.time()));
                        }
                        _ => {}
                    }
                }
            }
            m
        }

        /// Replays every case of a file, one case in memory at a time.
        pub fn replay_file(path: &Path) -> ProjSummary {
            let mut s = ProjSummary::default();
            let only = std::env::var("PROJ_CASE").ok();
            for case in cases(path) {
                if only
                    .as_ref()
                    .is_some_and(|c| case.header["name"].as_str() != Some(c.as_str()))
                {
                    continue;
                }
                s.cases += 1;
                let e = &case.header["entity"];
                let key = format!(
                    "{} {}",
                    e["kind"].as_str().unwrap_or("?"),
                    e["side"].as_str().unwrap_or("?")
                );
                match replay_case(&case) {
                    Ok(n) => {
                        s.ticks += n;
                        let k = s.by_kind.entry(key).or_default();
                        k.0 += 1;
                        k.1 += n;
                    }
                    Err(m) => s.failures.push(m),
                }
            }
            s
        }
    };
}

/// Bits of a launch file's `[x, y, z]` field.
pub fn bits3(v: &Value) -> [u64; 3] {
    super::f3(v).map(f64::to_bits)
}

/// A drop's motion against the expected one: bit for bit, except that the horizontal spread of
/// a hand drop reads the JVM's `Math.cos` / `Math.sin` intrinsics, which Rust's functions miss by
/// one unit in the last place for a few angles: x and z may then be one unit off (counted in
/// `ulp_lines`).
pub fn drop_matches(vel: [f64; 3], want: &Value, randomly: bool, ulp_lines: &mut usize) -> bool {
    let w = bits3(want);
    let got = vel.map(f64::to_bits);
    if got == w {
        return true;
    }
    let near = |a: u64, b: u64| a.abs_diff(b) <= 1;
    if !randomly && got[1] == w[1] && near(got[0], w[0]) && near(got[2], w[2]) {
        *ulp_lines += 1;
        return true;
    }
    false
}

/// 1.8.9.
#[cfg(feature = "v1_8")]
pub mod v1_8 {
    legacy_replay!(
        v1_8,
        super::super::world_of,
        // The falling block's state: `[id, meta]`.
        |v: &Value| ghast_physics::v1_8::BlockState::from_raw_vanilla(
            ((v[0].as_u64().unwrap() as u16) << 4) | (v[1].as_u64().unwrap() as u16 & 15)
        ),
        false,
        // No bobber states, no in-ground time on 1.8.
        |_: &Projectile, _: &mut Map<String, Value>| {}
    );

    /// The lines of `projectile_launch.jsonl.gz`: `Ok((lines compared, drop lines one unit off))`.
    pub fn replay_launches(path: &Path) -> Result<(usize, usize), String> {
        use ghast_physics::v1_8::launch::{self, DropNoise, LaunchSpec, Noise, Shooter};

        use super::bits3;
        let mut n = 0;
        let ulp_lines = &mut 0;
        for (k, line) in super::super::open_lines(path).enumerate() {
            let v: Value = serde_json::from_str(&line).unwrap();
            let yaw = f32_of(&v["yaw"]);
            let pitch = f32_of(&v["pitch"]);
            let seed = v["random_seed"].as_i64().unwrap();
            match v["type"].as_str().unwrap() {
                "launch" => {
                    let kind = v["kind"].as_str().unwrap();
                    let shooter = match kind {
                        "arrow" => Shooter::Arrow,
                        "fishing_bobber" => Shooter::Bobber,
                        _ => Shooter::Thrown,
                    };
                    let offset = match kind {
                        "experience_bottle" | "splash_potion" => -20.0,
                        _ => 0.0,
                    };
                    let spec =
                        LaunchSpec::new(f32_of(&v["power"]), offset, f32_of(&v["uncertainty"]));
                    let pos = f3(&v["shooter_pos"]);
                    let eye = f32_of(&v["eye_height"]);
                    let exact = launch::shoot(
                        shooter,
                        yaw,
                        pitch,
                        pos,
                        eye,
                        &spec,
                        Noise::from_seed(seed, shooter, 0.0),
                    );
                    if exact.pos.map(f64::to_bits) != bits3(&v["pos"])
                        || exact.vel.map(f64::to_bits) != bits3(&v["vel"])
                        || exact.yaw.to_bits() != f32_of(&v["rot_yaw"]).to_bits()
                        || exact.pitch.to_bits() != f32_of(&v["rot_pitch"]).to_bits()
                    {
                        return Err(format!("line {k}: launch {exact:?}"));
                    }
                    let noise = Noise::from_seed(seed, shooter, spec.uncertainty);
                    let spread = launch::shoot(shooter, yaw, pitch, pos, eye, &spec, noise);
                    if spread.vel.map(f64::to_bits) != bits3(&v["vel_spread"])
                        || spread.yaw.to_bits() != f32_of(&v["rot_yaw_spread"]).to_bits()
                        || spread.pitch.to_bits() != f32_of(&v["rot_pitch_spread"]).to_bits()
                    {
                        return Err(format!("line {k}: spread {spread:?}"));
                    }
                }
                "aimed" => {
                    let p = launch::aimed_power(f3(&v["dir"]), launch::aimed_noise(seed));
                    if p.map(f64::to_bits) != bits3(&v["power"]) {
                        return Err(format!("line {k}: aimed power {p:?}"));
                    }
                    if yaw.to_bits() != f32_of(&v["rot_yaw"]).to_bits()
                        || pitch.to_bits() != f32_of(&v["rot_pitch"]).to_bits()
                        || bits3(&v["pos"]) != bits3(&v["shooter_pos"])
                        || bits3(&v["vel"]) != [0; 3]
                    {
                        return Err(format!("line {k}: aimed start"));
                    }
                }
                _ => {
                    let randomly = b(&v["randomly"]);
                    let d = DropNoise::from_seed(seed);
                    let vel = if randomly {
                        launch::drop_velocity_random([d.0[0], d.0[1]])
                    } else {
                        launch::drop_velocity(yaw, pitch, d)
                    };
                    if !super::drop_matches(vel, &v["vel"], randomly, ulp_lines) {
                        return Err(format!("line {k}: drop vel {vel:?} (randomly {randomly})"));
                    }
                    let y = launch::drop_y(f64_of(&v["player_pos"][1]), f32_of(&v["eye_height"]));
                    if y.to_bits() != f64_of(&v["pos"][1]).to_bits() {
                        return Err(format!("line {k}: drop y"));
                    }
                }
            }
            n += 1;
        }
        Ok((n, *ulp_lines))
    }
}

/// 1.12.2 and 1.16.5: the bobber's state (`State` ordinals: 0 flying, 1 hooked, 2 bobbing) and an
/// arrow's in-ground time.
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
macro_rules! state_and_ground_time {
    ($v:ident) => {
        |p: &Projectile, m: &mut Map<String, Value>| {
            use ghast_physics::$v::projectile::BobberState;
            if p.kind() == ProjectileKind::FishingBobber {
                let st = match p.bobbing() {
                    BobberState::Flying => 0,
                    BobberState::Hooked => 1,
                    _ => 2,
                };
                m.insert("state".into(), json!(st));
            } else {
                m.insert("in_ground_time".into(), json!(p.in_ground_time()));
            }
        }
    };
}

/// 1.12.2.
#[cfg(feature = "v1_12")]
pub mod v1_12 {
    legacy_replay!(
        v1_12,
        super::super::v112::world_of,
        // The falling block's state: `[id, meta]`.
        |v: &Value| ghast_physics::v1_12::BlockState::from_raw_vanilla(
            ((v[0].as_u64().unwrap() as u16) << 4) | (v[1].as_u64().unwrap() as u16 & 15)
        ),
        false,
        state_and_ground_time!(v1_12),
        |p: &mut Projectile, _: &Value, pre: Option<&Value>| {
            use ghast_physics::v1_12::projectile::HookedEntity;
            if let Some(h) = pre.and_then(|pre| pre.get("hook")) {
                p.set_hooked(Some(if b(&h["removed"]) {
                    HookedEntity::removed()
                } else {
                    HookedEntity::new(super::unhex3(&h["pos"]), super::unhex32(&h["height"]))
                }));
            }
        }
    );

    /// The lines of `projectile_launch.jsonl.gz`: `Ok((lines compared, drop lines one unit off))`.
    pub fn replay_launches(path: &Path) -> Result<(usize, usize), String> {
        use ghast_physics::v1_12::launch::{self, DropNoise, LaunchSpec, Noise};

        use super::bits3;
        let mut n = 0;
        let ulp_lines = &mut 0;
        for (k, line) in super::super::open_lines(path).enumerate() {
            let v: Value = serde_json::from_str(&line).unwrap();
            let yaw = f32_of(&v["yaw"]);
            let pitch = f32_of(&v["pitch"]);
            let rot = |l: &launch::Launch| {
                l.yaw.to_bits() == f32_of(&v["rot_yaw"]).to_bits()
                    && l.pitch.to_bits() == f32_of(&v["rot_pitch"]).to_bits()
            };
            let seed = v["random_seed"].as_i64().unwrap();
            match v["type"].as_str().unwrap() {
                "launch" => {
                    let spec = LaunchSpec::new(
                        f32_of(&v["power"]),
                        f32_of(&v["offset"]),
                        f32_of(&v["uncertainty"]),
                    );
                    let arrow = matches!(v["kind"].as_str(), Some("arrow" | "spectral_arrow"));
                    let shoot = if arrow {
                        launch::shoot_arrow
                    } else {
                        launch::shoot
                    };
                    let motion = f3(&v["shooter_motion"]);
                    let og = b(&v["on_ground"]);
                    let exact = shoot(yaw, pitch, &spec, Noise::from_seed(seed, 0.0), motion, og);
                    if exact.vel.map(f64::to_bits) != bits3(&v["vel"]) || !rot(&exact) {
                        return Err(format!("line {k}: launch {exact:?}"));
                    }
                    let noise = Noise::from_seed(seed, spec.uncertainty);
                    let spread = shoot(yaw, pitch, &spec, noise, motion, og);
                    if spread.vel.map(f64::to_bits) != bits3(&v["vel_spread"]) {
                        return Err(format!("line {k}: spread vel {:?}", spread.vel));
                    }
                    let sp = f3(&v["shooter_pos"]);
                    let eye = sp[1] + f64::from(f32_of(&v["eye_height"]));
                    if launch::launch_y(eye).to_bits() != f64_of(&v["pos"][1]).to_bits() {
                        return Err(format!("line {k}: launch y"));
                    }
                }
                "bobber" => {
                    let (pos, l) = launch::bobber_cast(
                        yaw,
                        pitch,
                        f32_of(&v["prev_yaw"]),
                        f32_of(&v["prev_pitch"]),
                        f3(&v["shooter_pos"]),
                        f32_of(&v["eye_height"]),
                        launch::bobber_noise(seed),
                    );
                    if pos.map(f64::to_bits) != bits3(&v["pos"])
                        || l.vel.map(f64::to_bits) != bits3(&v["vel"])
                        || !rot(&l)
                    {
                        return Err(format!("line {k}: bobber {pos:?} {l:?}"));
                    }
                }
                "aimed" => {
                    let p = launch::aimed_power(f3(&v["dir"]), launch::bobber_noise(seed));
                    if p.map(f64::to_bits) != bits3(&v["power"]) {
                        return Err(format!("line {k}: aimed power {p:?}"));
                    }
                    if yaw.to_bits() != f32_of(&v["rot_yaw"]).to_bits()
                        || pitch.to_bits() != f32_of(&v["rot_pitch"]).to_bits()
                        || bits3(&v["pos"]) != bits3(&v["shooter_pos"])
                        || bits3(&v["vel"]) != [0; 3]
                    {
                        return Err(format!("line {k}: aimed start"));
                    }
                }
                _ => {
                    let randomly = b(&v["randomly"]);
                    let d = DropNoise::from_seed(seed);
                    let vel = if randomly {
                        launch::drop_velocity_random([d.0[0], d.0[1]])
                    } else {
                        launch::drop_velocity(yaw, pitch, d)
                    };
                    if !super::drop_matches(vel, &v["vel"], randomly, ulp_lines) {
                        return Err(format!("line {k}: drop vel {vel:?} (randomly {randomly})"));
                    }
                    let y = launch::drop_y(f64_of(&v["player_pos"][1]), f32_of(&v["eye_height"]));
                    if y.to_bits() != f64_of(&v["pos"][1]).to_bits() {
                        return Err(format!("line {k}: drop y"));
                    }
                }
            }
            n += 1;
        }
        Ok((n, *ulp_lines))
    }
}

/// 1.16.5.
#[cfg(feature = "v1_16_5")]
pub mod v1_16_5 {
    legacy_replay!(
        v1_16_5,
        super::super::v116::world_of,
        // The falling block's state: a global state id.
        |v: &Value| ghast_physics::v1_16_5::BlockState::from_id(v.as_u64().unwrap() as u16)
            .unwrap(),
        true,
        state_and_ground_time!(v1_16_5),
        |p: &mut Projectile, e: &Value, pre: Option<&Value>| {
            use ghast_physics::v1_16_5::projectile::HookedEntity;
            match pre {
                None => {
                    if let Some(u) = e.get("uuid_lsb") {
                        *p = p.clone().with_uuid_lsb(u.as_i64().unwrap());
                    }
                }
                Some(pre) => {
                    p.set_game_time(pre["game_time"].as_i64().unwrap());
                    if let Some(bite) = pre.get("biting") {
                        p.set_biting(b(bite));
                    }
                    if let Some(h) = pre.get("hook") {
                        p.set_hooked(Some(if b(&h["removed"]) {
                            HookedEntity::removed()
                        } else {
                            HookedEntity::new(
                                super::unhex3(&h["pos"]),
                                super::unhex32(&h["height"]),
                            )
                        }));
                    }
                }
            }
        }
    );

    /// The lines of `projectile_launch.jsonl.gz`: `Ok((lines compared, drop lines one unit off))`.
    pub fn replay_launches(path: &Path) -> Result<(usize, usize), String> {
        use ghast_physics::v1_16_5::launch::{self, DropNoise, LaunchSpec, Noise};

        use super::bits3;
        let mut n = 0;
        let ulp_lines = &mut 0;
        for (k, line) in super::super::open_lines(path).enumerate() {
            let v: Value = serde_json::from_str(&line).unwrap();
            let yaw = f32_of(&v["yaw"]);
            let pitch = f32_of(&v["pitch"]);
            let rot = |l: &launch::Launch| {
                l.yaw.to_bits() == f32_of(&v["rot_yaw"]).to_bits()
                    && l.pitch.to_bits() == f32_of(&v["rot_pitch"]).to_bits()
            };
            match v["type"].as_str().unwrap() {
                "launch" => {
                    let seed = v["random_seed"].as_i64().unwrap();
                    let spec = LaunchSpec::new(
                        f32_of(&v["power"]),
                        f32_of(&v["offset"]),
                        f32_of(&v["uncertainty"]),
                    );
                    let motion = f3(&v["shooter_motion"]);
                    let og = b(&v["on_ground"]);
                    let exact =
                        launch::shoot(yaw, pitch, &spec, Noise::from_seed(seed, 0.0), motion, og);
                    if exact.vel.map(f64::to_bits) != bits3(&v["vel"]) || !rot(&exact) {
                        return Err(format!("line {k}: launch {exact:?}"));
                    }
                    let spread = launch::shoot(
                        yaw,
                        pitch,
                        &spec,
                        Noise::from_seed(seed, spec.uncertainty),
                        motion,
                        og,
                    );
                    if spread.vel.map(f64::to_bits) != bits3(&v["vel_spread"]) {
                        return Err(format!("line {k}: spread vel {:?}", spread.vel));
                    }
                    let sp = f3(&v["shooter_pos"]);
                    let eye = sp[1] + f64::from(f32_of(&v["eye_height"]));
                    if launch::launch_y(eye).to_bits() != f64_of(&v["pos"][1]).to_bits() {
                        return Err(format!("line {k}: launch y"));
                    }
                }
                "bobber" => {
                    let seed = v["random_seed"].as_i64().unwrap();
                    let (pos, l) = launch::bobber_cast(
                        yaw,
                        pitch,
                        f3(&v["shooter_pos"]),
                        f32_of(&v["eye_height"]),
                        launch::bobber_noise(seed),
                    );
                    if pos.map(f64::to_bits) != bits3(&v["pos"])
                        || l.vel.map(f64::to_bits) != bits3(&v["vel"])
                        || !rot(&l)
                    {
                        return Err(format!("line {k}: bobber {pos:?} {l:?}"));
                    }
                }
                "aimed" => {
                    let p = launch::aimed_power(f3(&v["dir"]));
                    if p.map(f64::to_bits) != bits3(&v["power"]) {
                        return Err(format!("line {k}: aimed power {p:?}"));
                    }
                    if (yaw % 360.0).to_bits() != f32_of(&v["rot_yaw"]).to_bits()
                        || (pitch % 360.0).to_bits() != f32_of(&v["rot_pitch"]).to_bits()
                        || bits3(&v["pos"]) != bits3(&v["shooter_pos"])
                        || bits3(&v["vel"]) != [0; 3]
                    {
                        return Err(format!("line {k}: aimed start"));
                    }
                }
                _ => {
                    let seed = v["random_seed"].as_i64().unwrap();
                    let randomly = b(&v["randomly"]);
                    let d = DropNoise::from_seed(seed);
                    let vel = if randomly {
                        launch::drop_velocity_random([d.0[0], d.0[1]])
                    } else {
                        launch::drop_velocity(yaw, pitch, d)
                    };
                    if !super::drop_matches(vel, &v["vel"], randomly, ulp_lines) {
                        return Err(format!("line {k}: drop vel {vel:?} (randomly {randomly})"));
                    }
                    let eye = f64_of(&v["player_pos"][1]) + f64::from(f32_of(&v["eye_height"]));
                    if launch::drop_y(eye).to_bits() != f64_of(&v["pos"][1]).to_bits() {
                        return Err(format!("line {k}: drop y"));
                    }
                }
            }
            n += 1;
        }
        Ok((n, *ulp_lines))
    }
}
