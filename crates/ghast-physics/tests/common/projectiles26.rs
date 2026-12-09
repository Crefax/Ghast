//! Replay of the modern projectile goldens (`projectiles.jsonl.gz`, oracle `Projectiles.java` of
//! the shared modern harness): one entity per case (thrown items, arrows, hurting projectiles, the
//! fishing bobber, item entities, experience orbs, primed TNT, falling blocks), ticked as the
//! server or a client; every recorded field of every tick is compared bit for bit, including the
//! block hit of the tick (`clip`).

use std::collections::BTreeMap;
use std::path::Path;

use ghast_physics::modern::Side;
use ghast_physics::modern::drop::{Drop, DropKind, tick_drop};
use ghast_physics::modern::projectile::{
    BobberState, HookedEntity, Projectile, ProjectileHit, ProjectileKind, tick_projectile,
};
use serde_json::{Map, Value, json};

use super::v261::{Row, world_of};
use super::{Case, Mismatch, b, cases, f3, f32_of, f64_of, i};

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

fn hex(x: f64) -> Value {
    json!(format!("{:016x}", x.to_bits()))
}

fn hex3(v: [f64; 3]) -> Value {
    json!([hex(v[0]), hex(v[1]), hex(v[2])])
}

/// A `[hex, hex, hex]` double triple (the tick records' encoding).
pub(crate) fn unhex3(v: &Value) -> [f64; 3] {
    let h = |k: usize| f64::from_bits(u64::from_str_radix(v[k].as_str().unwrap(), 16).unwrap());
    [h(0), h(1), h(2)]
}

/// A hex float.
pub(crate) fn unhex32(v: &Value) -> f32 {
    f32::from_bits(u32::from_str_radix(v.as_str().unwrap(), 16).unwrap())
}

fn hex32(x: f32) -> Value {
    json!(format!("{:08x}", x.to_bits()))
}

fn clip_json(h: &ProjectileHit) -> Value {
    json!({
        "pos": [h.pos[0], h.pos[1], h.pos[2]],
        "face": h.face.name(),
        "loc": hex3(h.location),
        "inside": h.inside,
        "border": h.border,
    })
}

enum Ent {
    P(Projectile),
    D(Drop),
}

/// Replays one case: `Ok(ticks compared)`.
pub fn replay_case<R: Row>(case: &Case) -> Result<usize, Mismatch> {
    let name = case.header["name"].as_str().unwrap_or("?").to_string();
    let mm = |tick: i64, field: String, expected: String, actual: String| Mismatch {
        case: name.clone(),
        tick,
        field,
        expected,
        actual,
    };
    let mut world = world_of::<R>(&case.header);
    // Blocks changed during the case (`set_blocks`, header fill format): the world is rebuilt
    // with them appended to the fills.
    let mut fills = case.header["fills"].clone();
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
    let mut ent = if let Some(k) = ProjectileKind::from_entity_name(kind) {
        let mut p = Projectile::new(k, pos, vel)
            .with_rotation(f32_of(&e["yaw"]), f32_of(&e["pitch"]))
            .with_random_seed(seed)
            .with_on_ground(b(&e["on_ground"]))
            .with_fall_distance(f64_of(&e["fall_distance"]));
        if let Some(a) = e.get("acceleration_power") {
            p = p.with_acceleration_power(f64_of(a));
        }
        if let Some(d) = e.get("dangerous") {
            p = p.with_dangerous(b(d));
        }
        if e.get("owner").is_some_and(|o| o.as_bool() == Some(true)) {
            p = p.with_owner(Some(f3(&e["owner_pos"])), true);
        }
        if let Some(u) = e.get("uuid_lsb") {
            p = p.with_uuid_lsb(u.as_i64().unwrap());
        }
        Ent::P(p)
    } else {
        let k = DropKind::from_entity_name(kind).unwrap_or_else(|| panic!("kind {kind}"));
        let mut d = Drop::new(k, pos, vel)
            .with_id(i(&e["id"]))
            .with_random_seed(seed)
            .with_on_ground(b(&e["on_ground"]))
            .with_fall_distance(f64_of(&e["fall_distance"]));
        if let Some(f) = e.get("fuse") {
            d = d.with_fuse(i(f));
        }
        if let Some(u) = e.get("uuid_lsb") {
            d = d.with_uuid_lsb(u.as_i64().unwrap());
        }
        Ent::D(d)
    };
    // The box the oracle made.
    let size = [f32_of(&e["size"][0]), f32_of(&e["size"][1])];
    let dims = match &ent {
        Ent::P(p) => p.kind().dimensions(),
        Ent::D(d) => d.kind().dimensions(),
    };
    if [dims.0, dims.1] != size {
        return Err(mm(
            0,
            "size".into(),
            format!("{size:?}"),
            format!("{dims:?}"),
        ));
    }
    let mut n = 0;
    for (k, rec) in case.ticks.iter().enumerate() {
        let tick = rec["tick"].as_i64().unwrap();
        if let Some(set) = rec.get("set_blocks").and_then(Value::as_array) {
            fills.as_array_mut().unwrap().extend(set.iter().cloned());
            let mut h = case.header.clone();
            h["fills"] = fills.clone();
            world = world_of::<R>(&h);
        }
        // 26.4 orbs in lava: the game time their jump's random is seeded with.
        if let (Some(pre), Ent::D(d)) = (rec.get("pre"), &mut ent) {
            d.set_game_time(pre["game_time"].as_i64().unwrap());
        }
        // Fishing cases: what the client's packet handlers did before the tick.
        if let (Some(pre), Ent::P(p)) = (rec.get("pre"), &mut ent) {
            p.set_game_time(pre["game_time"].as_i64().unwrap());
            if let Some(bite) = pre.get("biting") {
                p.set_biting(b(bite));
            }
            if let Some(h) = pre.get("hook") {
                p.set_hooked(Some(if b(&h["removed"]) {
                    HookedEntity::removed()
                } else {
                    HookedEntity::new(unhex3(&h["pos"]), unhex32(&h["height"]))
                }));
            }
        }
        let hit = if k == 0 {
            None
        } else {
            match &mut ent {
                Ent::P(p) => tick_projectile::<R, _>(p, side, &world),
                Ent::D(d) => {
                    tick_drop::<R, _>(d, side, &world);
                    None
                }
            }
        };
        let actual = record(&ent, hit.as_ref());
        let exp = rec.as_object().unwrap();
        for (key, ev) in exp {
            // Drops keep the rotation they were spawned with (not modelled).
            if key == "tick"
                || key == "pre"
                || key == "set_blocks"
                || key == "rot" && matches!(ent, Ent::D(_))
            {
                continue;
            }
            let av = actual.get(key).cloned().unwrap_or(Value::Null);
            if &av != ev {
                return Err(mm(tick, key.clone(), ev.to_string(), av.to_string()));
            }
        }
        if exp.get("clip").is_none() && actual.get("clip").is_some() {
            return Err(mm(
                tick,
                "clip".into(),
                "none".into(),
                actual["clip"].to_string(),
            ));
        }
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
                ProjectileKind::Arrow | ProjectileKind::SpectralArrow | ProjectileKind::Trident => {
                    m.insert("in_ground".into(), json!(p.in_ground()));
                    m.insert("in_ground_time".into(), json!(p.in_ground_time()));
                    m.insert("life".into(), json!(p.life()));
                }
                ProjectileKind::FishingBobber => {
                    // FishHookState ordinals
                    let st = match p.bobbing() {
                        BobberState::Flying => 0,
                        BobberState::Hooked => 1,
                        _ => 2,
                    };
                    m.insert("state".into(), json!(st));
                    m.insert("life".into(), json!(p.life()));
                }
                _ => {}
            }
        }
        Ent::D(d) => {
            m.insert("pos".into(), hex3(d.pos()));
            m.insert("vel".into(), hex3(d.vel()));
            m.insert("ground".into(), json!(d.on_ground()));
            m.insert("water".into(), json!(d.in_water()));
            m.insert("removed".into(), json!(d.removed()));
            m.insert("fall".into(), hex(d.fall_distance()));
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
pub fn replay_file<R: Row>(path: &Path) -> ProjSummary {
    let mut s = ProjSummary::default();
    for case in cases(path) {
        s.cases += 1;
        let e = &case.header["entity"];
        let key = format!(
            "{} {}",
            e["kind"].as_str().unwrap_or("?"),
            e["side"].as_str().unwrap_or("?")
        );
        match replay_case::<R>(&case) {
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

/// The launch records of `projectile_launch.jsonl.gz` under rule set `R` (its sine table):
/// `Ok(lines compared)`.
pub fn replay_launches<R: Row>(path: &Path) -> Result<usize, String> {
    use ghast_physics::modern::launch::{self, DropNoise, LaunchSpec, Noise};
    let mut n = 0;
    for (k, line) in super::open_lines(path).enumerate() {
        let v: Value = serde_json::from_str(&line).unwrap();
        let yaw = f32_of(&v["yaw"]);
        let pitch = f32_of(&v["pitch"]);
        let seed = v["random_seed"].as_i64().unwrap();
        if v["type"] == "launch" {
            let spec = LaunchSpec::new(
                f32_of(&v["power"]),
                f32_of(&v["offset"]),
                f32_of(&v["uncertainty"]),
                0.1,
            );
            let motion = f3(&v["shooter_motion"]);
            let og = b(&v["on_ground"]);
            let exact =
                launch::shoot_in::<R>(yaw, pitch, &spec, Noise::from_seed(seed, 0.0), motion, og);
            let spread = launch::shoot_in::<R>(
                yaw,
                pitch,
                &spec,
                Noise::from_seed(seed, spec.uncertainty),
                motion,
                og,
            );
            let want = f3(&v["vel"]);
            if exact.vel.map(f64::to_bits) != want.map(f64::to_bits) {
                return Err(format!("line {k}: vel {:?} != {want:?}", exact.vel));
            }
            if exact.yaw.to_bits() != f32_of(&v["rot_yaw"]).to_bits()
                || exact.pitch.to_bits() != f32_of(&v["rot_pitch"]).to_bits()
            {
                return Err(format!("line {k}: rotation {} {}", exact.yaw, exact.pitch));
            }
            let want = f3(&v["vel_spread"]);
            if spread.vel.map(f64::to_bits) != want.map(f64::to_bits) {
                return Err(format!("line {k}: spread vel {:?} != {want:?}", spread.vel));
            }
            // The spread stays within its bound around the expected launch (no shooter motion).
            let none = launch::shoot_in::<R>(yaw, pitch, &spec, Noise::NONE, [0.0; 3], true);
            let with = launch::shoot_in::<R>(
                yaw,
                pitch,
                &spec,
                Noise::from_seed(seed, spec.uncertainty),
                [0.0; 3],
                true,
            );
            for a in 0..3 {
                assert!((with.vel[a] - none.vel[a]).abs() <= launch::max_spread(&spec) + 1e-12);
            }
        } else {
            let randomly = b(&v["randomly"]);
            let d = DropNoise::from_seed(seed);
            let vel = if randomly {
                launch::drop_velocity_random_in::<R>([d.0[0], d.0[1]])
            } else {
                launch::drop_velocity_in::<R>(yaw, pitch, d)
            };
            let want = f3(&v["vel"]);
            if vel.map(f64::to_bits) != want.map(f64::to_bits) {
                return Err(format!(
                    "line {k}: drop vel {vel:?} != {want:?} (randomly {randomly})"
                ));
            }
            let eye = f64_of(&v["player_pos"][1]) + f64::from(f32_of(&v["eye_height"]));
            if launch::drop_y(eye).to_bits() != f64_of(&v["pos"][1]).to_bits() {
                return Err(format!("line {k}: drop y"));
            }
        }
        n += 1;
    }
    Ok(n)
}
