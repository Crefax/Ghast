//! 1.16.5 golden replay (format: `oracle/README.md`, section "1.16.5").

use ghast_physics::v1_16_5::{
    self, Effects, Enchantments, MovementInput, PlayerState, Pose, SentState,
};
use ghast_physics::{Abilities, Packet, Packets, TickInput};
use serde_json::{Value, json};

use super::{
    Case, MOVEMENT_PACKETS, Mismatch, ORACLE_NAME, Teams, b, diff, f3, f32_of, f64_of, i, jf32,
    jf64, keys_of,
};

/// The case's world: fills of global state ids inside the loaded chunk rectangles.
pub fn world_of(header: &Value) -> v1_16_5::MemoryWorld {
    let mut w = v1_16_5::memory_world();
    for r in header["loaded_chunks"].as_array().unwrap() {
        let r: Vec<i32> = r.as_array().unwrap().iter().map(i).collect();
        w.load_chunks(r[0], r[1], r[2], r[3]);
    }
    for f in header["fills"].as_array().unwrap() {
        let f: Vec<i32> = f.as_array().unwrap().iter().map(i).collect();
        w.fill_raw([f[0], f[1], f[2]], [f[3], f[4], f[5]], f[6] as u16);
    }
    w
}

fn pose_of(s: &str) -> Pose {
    match s {
        "standing" => Pose::Standing,
        "crouching" => Pose::Crouching,
        "swimming" => Pose::Swimming,
        // The physics never glides: its FallFlying pose is the riptide spin's box.
        "fall_flying" | "spin_attack" => Pose::FallFlying,
        "sleeping" => Pose::Sleeping,
        other => panic!("pose {other}"),
    }
}

fn pose_name(p: Pose, glide: bool) -> &'static str {
    match p {
        Pose::Standing => "standing",
        Pose::Crouching => "crouching",
        Pose::Swimming => "swimming",
        Pose::FallFlying if glide => "fall_flying",
        Pose::FallFlying => "spin_attack",
        Pose::Sleeping => "sleeping",
        other => panic!("a pose this harness has no name for: {other:?}"),
    }
}

/// Effects from an `[[id, amplifier], …]` list (setup or an `effects` event).
fn effects_of(list: &Value) -> Effects {
    let mut effects = Effects::default();
    for e in list.as_array().unwrap() {
        match (i(&e[0]), i(&e[1])) {
            (8, amp) => effects.jump_boost = Some(amp),
            (15, _) => effects.blindness = true,
            (25, amp) => effects.levitation = Some(amp),
            (28, _) => effects.slow_falling = true,
            (30, _) => effects.dolphins_grace = true,
            (id, _) => panic!("effect {id} not modelled"),
        }
    }
    effects
}

fn uuid_of(s: &str) -> u128 {
    u128::from_str_radix(&s.replace('-', ""), 16).expect("uuid")
}

/// Player state from the tick-0 record plus header-only data.
pub fn player_of(header: &Value, t0: &Value) -> PlayerState {
    let s = &t0["state"];
    let setup = &header["setup"];
    let bb = &s["bb"];
    let mut p = PlayerState::new(f3(&s["pos"]), f32_of(&s["yaw"]), f32_of(&s["pitch"]));
    p.pose = pose_of(s["pose"].as_str().unwrap());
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
    p.fall_distance = f32_of(&s["fall_distance"]);
    p.movement_multiplier = f3(&s["movement_multiplier"]);
    p.touching_water = b(&s["touching_water"]);
    p.submerged_in_water = b(&s["submerged_in_water"]);
    p.water_height = f64_of(&s["water_height"]);
    p.lava_height = f64_of(&s["lava_height"]);
    p.first_update = b(&s["first_update"]);
    p.swimming = b(&s["swimming"]);
    p.sprinting = b(&s["sprinting"]);
    p.in_sneaking_pose = b(&s["in_sneaking_pose"]);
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
    p.movement_speed_base = f64_of(&setup["movement_speed_base"]);
    // The oracle gives setup modifier k the UUID (most 0x6f7261636c65, least k); the UUID decides
    // the order modifiers of one operation are applied in.
    for (k, m) in setup["speed_modifiers"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let uuid = (0x6f72_6163_6c65_u128 << 64) | k as u128;
        p.speed_modifiers
            .insert(uuid, f64_of(&m[0]), i(&m[1]) as u8);
    }
    // The client's sprint modifier comes after the server's (setup applies properties first).
    p.speed_modifiers.set_sprint(p.sprinting);
    p.spectator = setup["game_mode"] == "spectator";
    p.fly_toggle_timer = i(&s["fly_toggle_timer"]);
    p.sprint_toggle_timer = i(&s["sprint_toggle_timer"]);
    p.ticks_since_sprinting_changed = i(&s["ticks_since_sprinting_changed"]);
    p.food_level = i(&s["food_level"]);
    p.age = i(&s["age"]);
    p.auto_jump = setup["auto_jump"].as_bool().unwrap_or(false);
    p.auto_jump_enabled = b(&s["auto_jump_enabled"]);
    p.ticks_to_next_autojump = i(&s["ticks_to_next_autojump"]);
    let inp = &s["input"];
    p.input = MovementInput {
        forward: f32_of(&inp["forward"]),
        sideways: f32_of(&inp["sideways"]),
        jumping: b(&inp["jump"]),
        sneaking: b(&inp["sneak"]),
        pressing_forward: inp["pressing_forward"].as_bool().unwrap_or(false),
        pressing_back: inp["pressing_back"].as_bool().unwrap_or(false),
        pressing_left: inp["pressing_left"].as_bool().unwrap_or(false),
        pressing_right: inp["pressing_right"].as_bool().unwrap_or(false),
    };
    let sent = &s["sent"];
    p.sent = SentState {
        pos: f3(&sent["pos"]),
        yaw: f32_of(&sent["yaw"]),
        pitch: f32_of(&sent["pitch"]),
        on_ground: b(&sent["on_ground"]),
        sprinting: b(&sent["sprinting"]),
        sneaking: b(&sent["sneaking"]),
        ticks_since_pos: i(&sent["ticks_since_pos"]),
    };
    p.effects = effects_of(&setup["effects"]);
    p.enchantments = Enchantments {
        depth_strider: i(&setup["depth_strider"]) as u8,
        soul_speed: i(&setup["soul_speed"]) as u8,
    };
    p.eye_fluid = match s.get("submerged_fluid").and_then(Value::as_str) {
        Some("water") => Some(ghast_data::FluidKind::Water),
        Some("lava") => Some(ghast_data::FluidKind::Lava),
        _ => None,
    };
    p
}

/// The state in the oracle's 1.16.5 record layout.
pub fn state_json(p: &PlayerState, w: &v1_16_5::MemoryWorld, using_item: bool) -> Value {
    state_json_ext(p, None, w, using_item)
}

/// [`state_json`] with the extension state (the glide flag and pose).
pub fn state_json_ext(
    p: &PlayerState,
    x: Option<&v1_16_5::PlayerExt>,
    w: &v1_16_5::MemoryWorld,
    using_item: bool,
) -> Value {
    let (fall_flying, glide_pose) = x.map_or((false, false), |x| (x.fall_flying, x.glide_pose));
    let bb = p.bb;
    let (wd, ht) = p.pose.dimensions();
    json!({
        "pos": [jf64(p.pos[0]), jf64(p.pos[1]), jf64(p.pos[2])],
        "bb": [jf64(bb.min_x), jf64(bb.min_y), jf64(bb.min_z), jf64(bb.max_x), jf64(bb.max_y), jf64(bb.max_z)],
        "vel": [jf64(p.vel[0]), jf64(p.vel[1]), jf64(p.vel[2])],
        "yaw": jf32(p.yaw),
        "pitch": jf32(p.pitch),
        "on_ground": p.on_ground,
        "horizontal_collision": p.horizontal_collision,
        "vertical_collision": p.vertical_collision,
        "fall_distance": jf32(p.fall_distance),
        "movement_multiplier": [jf64(p.movement_multiplier[0]), jf64(p.movement_multiplier[1]), jf64(p.movement_multiplier[2])],
        "pose": pose_name(p.pose, glide_pose),
        "width": jf32(wd),
        "height": jf32(ht),
        "eye_height": jf32(p.eye_height()),
        "touching_water": p.touching_water,
        "submerged_in_water": p.submerged_in_water,
        "submerged_fluid": match p.eye_fluid {
            Some(ghast_data::FluidKind::Water) => json!("water"),
            Some(ghast_data::FluidKind::Lava) => json!("lava"),
            None => Value::Null,
        },
        "velocity_modified": false,
        "water_height": jf64(p.water_height),
        "lava_height": jf64(p.lava_height),
        "in_lava": p.in_lava(),
        "first_update": p.first_update,
        "climbing": v1_16_5::is_climbing(p, w),
        "swimming": p.is_swimming(),
        "sprinting": p.sprinting,
        "sneaking": p.sneaking(),
        "in_sneaking_pose": p.in_sneaking_pose,
        "fall_flying": fall_flying,
        "using_item": using_item,
        "no_clip": p.no_clip,
        "step_height": jf32(v1_16_5::STEP_HEIGHT),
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
        "upward_speed": jf32(0.0),
        "flying_speed": jf32(p.flying_speed),
        "movement_speed": jf32(p.movement_speed),
        "movement_speed_attr": jf64(p.movement_speed_attr()),
        "last_block_pos": null,
        "fly_toggle_timer": p.fly_toggle_timer,
        "sprint_toggle_timer": p.sprint_toggle_timer,
        "ticks_since_sprinting_changed": p.ticks_since_sprinting_changed,
        "auto_jump_enabled": p.auto_jump_enabled,
        "ticks_to_next_autojump": p.ticks_to_next_autojump,
        "food_level": p.food_level,
        "age": p.age,
        "input": {
            "forward": jf32(p.input.forward),
            "sideways": jf32(p.input.sideways),
            "jump": p.input.jumping,
            "sneak": p.input.sneaking,
            "pressing_forward": p.input.pressing_forward,
            "pressing_back": p.input.pressing_back,
            "pressing_left": p.input.pressing_left,
            "pressing_right": p.input.pressing_right,
        },
        "sent": {
            "pos": [jf64(p.sent.pos[0]), jf64(p.sent.pos[1]), jf64(p.sent.pos[2])],
            "yaw": jf32(p.sent.yaw),
            "pitch": jf32(p.sent.pitch),
            "on_ground": p.sent.on_ground,
            "sprinting": p.sent.sprinting,
            "sneaking": p.sent.sneaking,
            "ticks_since_pos": p.sent.ticks_since_pos,
        },
    })
}

fn action(id: i32, name: &str) -> Value {
    json!({"name": "entity_action", "action": id, "action_name": name})
}

/// A packet in the oracle's 1.16.5 record layout.
pub fn packet_json(p: &Packet) -> Value {
    match *p {
        Packet::StartSneaking => action(0, "press_shift_key"),
        Packet::StopSneaking => action(1, "release_shift_key"),
        Packet::StartSprinting => action(3, "start_sprinting"),
        Packet::StopSprinting => action(4, "stop_sprinting"),
        Packet::Abilities(a) => json!({"name": "abilities", "flying": a.flying}),
        Packet::StartFallFlying => action(8, "start_fall_flying"),
        Packet::StartRidingJump { strength } => json!({
            "name": "entity_action", "action": 5, "action_name": "start_riding_jump",
            "jump_boost": strength,
        }),
        Packet::SteerVehicle {
            sideways,
            forward,
            jump,
            sneak,
        } => {
            json!({"name": "steer_vehicle", "sideways": jf32(sideways), "forward": jf32(forward), "jump": jump, "sneak": sneak})
        }
        Packet::MoveVehicle {
            pos, yaw, pitch, ..
        } => json!({
            "name": "vehicle_move", "pos": [jf64(pos[0]), jf64(pos[1]), jf64(pos[2])],
            "yaw": jf32(yaw), "pitch": jf32(pitch),
        }),
        Packet::PaddleBoat { left, right } => {
            json!({"name": "steer_boat", "left": left, "right": right})
        }
        other => super::packet_json(&other),
    }
}

fn aabb_of(v: &Value) -> ghast_physics::math::Aabb {
    ghast_physics::math::Aabb::new(
        f64_of(&v[0]),
        f64_of(&v[1]),
        f64_of(&v[2]),
        f64_of(&v[3]),
        f64_of(&v[4]),
        f64_of(&v[5]),
    )
}

/// Spawned entities of a case: id -> (type, scoreboard name).
fn spawned(e: &Value, out: &mut std::collections::HashMap<i64, (String, String)>) {
    let ty = e["entity"].as_str().unwrap().to_string();
    let name = match e.get("name").and_then(Value::as_str) {
        Some(n) => n.to_string(),
        None => e["uuid"].as_str().unwrap().to_string(),
    };
    out.insert(e["id"].as_i64().unwrap(), (ty, name));
}

/// `instanceof LivingEntity` for the types of the oracle's entity cases.
fn living(name: &str) -> bool {
    !matches!(name, "boat" | "minecart" | "item" | "firework_rocket")
}

/// The use-key model of the harness (`MinecraftClient.handleInputEvents` with the crosshair on
/// nothing): a press uses the item, a held key retries once the 4-tick cooldown has run out.
#[derive(Default)]
struct UseKey {
    down: bool,
    cooldown: i32,
    using: bool,
    /// Player ticks the current use has lasted.
    held: u32,
}

impl UseKey {
    /// Returns how long the use lasted when the key released it this tick.
    fn tick(&mut self, down: bool, can_use: bool) -> Option<u32> {
        let press = down && !self.down;
        self.down = down;
        if self.cooldown > 0 {
            self.cooldown -= 1;
        }
        let mut released = None;
        if self.using {
            if !down {
                self.using = false;
                released = Some(self.held);
            }
        } else if press {
            self.start(can_use);
        }
        if down && self.cooldown == 0 && !self.using {
            self.start(can_use);
        }
        released
    }

    fn start(&mut self, can_use: bool) {
        self.cooldown = 4;
        if can_use {
            self.using = true;
            self.held = 0;
        }
    }
}

/// Replays one 1.16.5 case.
pub fn replay(case: &Case) -> Result<usize, Mismatch> {
    let name = case.header["name"].as_str().unwrap_or("?").to_string();
    let mut world = world_of(&case.header);
    let t0 = &case.ticks[0];
    let mut p = player_of(&case.header, t0);
    let mm = |tick: i64, (field, expected, actual): (String, String, String)| Mismatch {
        case: name.clone(),
        tick,
        field,
        expected,
        actual,
    };
    let mut out = Packets::new();
    // Entity cases: the teams and the spawned entities.
    let mut teams = Teams::default();
    let mut kinds: std::collections::HashMap<i64, (String, String)> =
        std::collections::HashMap::new();
    // Movement state beyond the player (`setup.ext`: dimension, riptide): the extended tick.
    let mut ext: Option<v1_16_5::PlayerExt> = None;
    // Riptide: the trident's level, the level's rain (the oracle's biome is plains; the nether
    // has no sky light), the harness's use key.
    let (mut riptide, mut raining, mut trident) = (0u8, false, false);
    // Elytra cases: the chest item (an elytra at max damage - 1 cannot glide).
    let mut glide_case = false;
    // A firework rocket in the hand: `FireworkItem.use` never starts an item use.
    let mut rocket_hand = false;
    // Piston cases (`setup.ext.pistons`): moving blocks, the watched region's blocks.
    let watch: Option<Vec<i32>> = case.header["setup"]
        .get("ext")
        .and_then(|x| x.get("pistons"))
        .map(|x| x["watch"].as_array().unwrap().iter().map(i).collect());
    let mut pistons = v1_16_5::Pistons::new();
    let mut piston_ext = v1_16_5::PlayerExt::new();
    let mut edits = v1_16_5::Edits::new();
    let mut snapshot = watch.as_ref().map(|w| watch_snapshot(&world, w));
    // The client world's time (advanced after each tick, set by time packets).
    let mut world_time: i64 = 0;
    // Other entities' piston state carried between ticks: on the ground, budget, multiplier.
    let mut piston_carry: std::collections::HashMap<i64, (bool, v1_16_5::PistonCarry)> =
        std::collections::HashMap::new();
    // Shulkers' client state: attached face, peek, `openProgress` after and before its tick.
    let mut shulkers: std::collections::HashMap<i64, (u8, u8, f32, f32)> =
        std::collections::HashMap::new();
    let mut scratch_ext = v1_16_5::PlayerExt::new();
    if let Some(x) = case.header["setup"].get("ext") {
        for t in x["teams"].as_array().unwrap() {
            teams.apply(t);
        }
        for e in x["entities"].as_array().unwrap() {
            spawned(e, &mut kinds);
        }
        let mut e = v1_16_5::PlayerExt::new();
        let mut on = false;
        if let Some(d) = x.get("dimension").and_then(Value::as_str) {
            e.ultrawarm = match d {
                "the_nether" => true,
                other => panic!("dimension {other}"),
            };
            on = true;
        }
        if x.get("glide").and_then(Value::as_bool) == Some(true) {
            glide_case = true;
            e.elytra = x.get("chest").and_then(Value::as_str) == Some("elytra")
                && x.get("chest_damage").map_or(0, i) < 431;
            e.fall_flying = x.get("fall_flying").and_then(Value::as_bool) == Some(true);
            on = true;
        }
        rocket_hand = x.get("hand").and_then(Value::as_str) == Some("firework_rocket");
        if let Some(h) = x.get("hand").and_then(Value::as_str)
            && h != "firework_rocket"
        {
            assert_eq!(h, "trident", "hand item {h}");
            trident = true;
            riptide = x.get("riptide").map_or(0, |v| i(v) as u8);
            raining = x.get("raining").and_then(Value::as_bool).unwrap_or(false)
                && x.get("dimension").is_none();
            on = true;
        }
        if on {
            ext = Some(e);
        }
    }
    if let Some(d) = diff(
        "state",
        &t0["state"],
        &state_json_ext(&p, ext.as_ref(), &world, false),
    ) {
        return Err(mm(0, d));
    }
    // Riding cases (`setup.ext.ride`): the boat (entity 100) and whether the player is on it.
    let mut boat: Option<v1_16_5::Boat> = None;
    // Or the minecart (entity 100) the player sits in.
    let mut cart: Option<v1_16_5::Minecart> = None;
    // Or the living mount (entity 100, `setup.ext.mount`).
    let mut mount: Option<v1_16_5::Mount> = None;
    // Boarding cases (`setup.ext.mount.watch`): the mount is watched (ticked without a rider)
    // until the server seats the player, and again after it got off.
    let mut watching = false;
    let mut riding = false;
    // The passengers of the boat (entity 100) by the last set-passengers packet.
    let mut boat_list: Vec<i64> = Vec::new();
    if let Some(x) = case.header["setup"].get("ext")
        && x.get("ride").and_then(Value::as_bool) == Some(true)
    {
        let sp = x["entities"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == 100)
            .expect("the boat");
        // The spawn packet's angle byte.
        let byte = (f32_of(&sp["yaw"]) * 256.0 / 360.0).floor() as i32 as i8;
        if let Some(kind) = v1_16_5::MountKind::from_name(sp["entity"].as_str().unwrap()) {
            // The mob spawn packet's angle bytes: `(byte) (yaw * 256 / 360)` (truncated).
            let byte = (f32_of(&sp["yaw"]) * 256.0 / 360.0) as i32 as i8;
            let yaw = f32::from(byte) * 360.0 / 256.0;
            let ms = &x["mount"];
            watching = ms.get("watch").and_then(Value::as_bool) == Some(true);
            let mut m = if watching {
                v1_16_5::Mount::watched(kind, f3(&sp["pos"]), yaw, 0.0, yaw)
            } else {
                v1_16_5::Mount::new(kind, f3(&sp["pos"]), yaw, 0.0, yaw)
            };
            m.saddled = b(&ms["saddled"]);
            if let Some(s) = ms.get("speed") {
                m.speed_attribute = f64_of(s);
            }
            if let Some(j) = ms.get("jump") {
                m.jump_attribute = f64_of(j);
            }
            let stick = match kind {
                v1_16_5::MountKind::Pig => "carrot_on_a_stick",
                v1_16_5::MountKind::Strider => "warped_fungus_on_a_stick",
                _ => "-",
            };
            m.rider_holds_stick = ms.get("hand").and_then(Value::as_str) == Some(stick);
            if let Some(v) = ms.get("spawn_velocity") {
                // MobSpawnS2CPacket: `(int) (clamp(v, -3.9, 3.9) * 8000)` of the server's velocity.
                let q = |k: usize| ((i(&v[k]) as f64 / 8000.0).clamp(-3.9, 3.9) * 8000.0) as i16;
                m.spawn_velocity(q(0), q(1), q(2));
            }
            mount = Some(m);
        } else if sp["entity"] == "minecart" {
            cart = Some(v1_16_5::Minecart::new(
                f3(&sp["pos"]),
                f32::from(byte) * 360.0 / 256.0,
                0.0,
            ));
        } else {
            boat = Some(v1_16_5::Boat::new(
                f3(&sp["pos"]),
                f32::from(byte) * 360.0 / 256.0,
                0.0,
            ));
        }
        if ext.is_none() {
            ext = Some(v1_16_5::PlayerExt::new());
        }
    }
    let mut use_key = UseKey::default();
    // Where the client world files the player (its position after its last tick).
    let mut filed = p.pos;
    for (k, rec) in case.ticks[1..].iter().enumerate() {
        // The record before this tick (where the other entities were when it began).
        let prev_rec = &case.ticks[k];
        let t = rec["t"].as_i64().unwrap();
        // Piston cases record the other entities as they were when their own ticks ended
        // (before the moving blocks pushed them): what their pushes on the player used. The
        // record's boxes after the tick are what the moving blocks' pushes must give.
        let full_rec = rec;
        let mid_rec;
        let rec = match rec.get("pistons").and_then(|x| x.get("entities_mid")) {
            Some(mid) => {
                let mut r = rec.clone();
                if let Some(list) = r.get_mut("entities").and_then(Value::as_array_mut) {
                    for e in list.iter_mut() {
                        if let Some(m) = mid.as_array().unwrap().iter().find(|m| m["id"] == e["id"])
                        {
                            e["post"] = m["post"].clone();
                            e["pos"] = m["pos"].clone();
                        }
                    }
                }
                mid_rec = r;
                &mid_rec
            }
            None => rec,
        };
        let input = &rec["input"];
        out.clear();
        let mut sent: Vec<Value> = Vec::new();
        if let Some(events) = input.get("events").and_then(Value::as_array) {
            for e in events {
                match e["type"].as_str().unwrap() {
                    "velocity" => p.apply_velocity_packet(i(&e["x"]), i(&e["y"]), i(&e["z"])),
                    "explosion" => {
                        // onExplosion: `setVelocity(getVelocity().add(..))` of the packet's floats.
                        let k = super::explosion_f32(e);
                        for (v, k) in p.vel.iter_mut().zip(k) {
                            *v += k;
                        }
                    }
                    "teleport" => {
                        // onPlayerPositionLook: a riding player (age above 0) leaves its vehicle
                        // first (`method_29239`).
                        if riding && p.age > 0 {
                            riding = false;
                            if let Some(bt) = boat.as_mut() {
                                bt.leave();
                            }
                            boat_list.retain(|&v| v != 1);
                        }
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
                    "abilities" => p.apply_abilities(Abilities {
                        invulnerable: b(&e["invulnerable"]),
                        flying: b(&e["flying"]),
                        allow_flying: b(&e["allow_flying"]),
                        creative: b(&e["creative"]),
                        fly_speed: f32_of(&e["fly_speed"]),
                        walk_speed: f32_of(&e["walk_speed"]),
                    }),
                    "effects" => p.effects = effects_of(&e["effects"]),
                    "speed_attribute" => {
                        let mods: Vec<(u128, f64, u8)> = e["modifiers"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|m| {
                                (
                                    uuid_of(m[0].as_str().unwrap()),
                                    f64_of(&m[1]),
                                    i(&m[2]) as u8,
                                )
                            })
                            .collect();
                        p.apply_speed_attribute(f64_of(&e["base"]), &mods);
                    }
                    // Other entities: their boxes come with the tick record.
                    "spawn" => spawned(e, &mut kinds),
                    "team" => teams.apply(e),
                    // The server's moves of the living mount.
                    "entity_move" | "entity_rel" | "entity_look"
                        if e["id"] == 100 && mount.is_some() =>
                    {
                        let m = mount.as_mut().unwrap();
                        let byte = |v: &Value| (f32_of(v) * 256.0 / 360.0) as i32 as i8;
                        let on_ground = e.get("on_ground").is_none_or(b);
                        match e["type"].as_str().unwrap() {
                            "entity_move" => {
                                m.server_teleport(f3(&e["pos"]), byte(&e["yaw"]), 0, on_ground);
                            }
                            "entity_rel" => {
                                let d = &e["delta"];
                                m.server_update(
                                    Some([i(&d[0]) as i16, i(&d[1]) as i16, i(&d[2]) as i16]),
                                    None,
                                    on_ground,
                                );
                            }
                            _ => m.server_update(None, Some((byte(&e["yaw"]), 0)), on_ground),
                        }
                    }
                    "mount_velocity" => mount.as_mut().unwrap().server_velocity(
                        i(&e["x"]) as i16,
                        i(&e["y"]) as i16,
                        i(&e["z"]) as i16,
                    ),
                    "mount_boost" => mount.as_mut().unwrap().boost(i(&e["time"])),
                    // The server's slot update of the selected hotbar slot: the stick in hand.
                    "mount_hand" => {
                        let m = mount.as_mut().unwrap();
                        let stick = match m.kind {
                            v1_16_5::MountKind::Pig => "carrot_on_a_stick",
                            v1_16_5::MountKind::Strider => "warped_fungus_on_a_stick",
                            _ => "-",
                        };
                        m.rider_holds_stick = e.get("item").and_then(Value::as_str) == Some(stick);
                    }
                    "mount_head" => {
                        let byte = (f32_of(&e["yaw"]) * 256.0 / 360.0) as i32 as i8;
                        mount.as_mut().unwrap().server_head_yaw(byte);
                    }
                    "mount_flags" => mount
                        .as_mut()
                        .unwrap()
                        .server_horse_flags(i(&e["flags"]) as u8),
                    "mount_move_look" => {
                        let byte = (f32_of(&e["yaw"]) * 256.0 / 360.0) as i32 as i8;
                        let d = &e["delta"];
                        mount.as_mut().unwrap().server_update(
                            Some([i(&d[0]) as i16, i(&d[1]) as i16, i(&d[2]) as i16]),
                            Some((byte, 0)),
                            b(&e["on_ground"]),
                        );
                    }
                    // The server's moves of the minecart the player sits in.
                    "entity_move" | "entity_rel" | "entity_look"
                        if e["id"] == 100 && cart.is_some() =>
                    {
                        let c = cart.as_mut().unwrap();
                        // The harness's angle byte of these packets: `(int) (yaw * 256 / 360)`.
                        let byte = |v: &Value| (f32_of(v) * 256.0 / 360.0) as i32 as i8;
                        match e["type"].as_str().unwrap() {
                            "entity_move" => c.server_teleport(f3(&e["pos"]), byte(&e["yaw"]), 0),
                            "entity_rel" => {
                                let d = &e["delta"];
                                c.server_update(
                                    Some([i(&d[0]) as i16, i(&d[1]) as i16, i(&d[2]) as i16]),
                                    None,
                                );
                            }
                            _ => c.server_update(None, Some((byte(&e["yaw"]), 0))),
                        }
                    }
                    // The server's moves of the boat (interpolated unless the player drives it).
                    "entity_move" | "entity_rel" | "entity_look"
                        if e["id"] == 100 && boat.is_some() =>
                    {
                        let bt = boat.as_mut().unwrap();
                        let byte = |v: &Value| (f32_of(v) * 256.0 / 360.0) as i32 as i8;
                        let on_ground = e.get("on_ground").is_none_or(b);
                        match e["type"].as_str().unwrap() {
                            "entity_move" => {
                                bt.server_teleport(f3(&e["pos"]), byte(&e["yaw"]), 0, on_ground);
                            }
                            "entity_rel" => {
                                let d = &e["delta"];
                                bt.server_update(
                                    Some([i(&d[0]) as i16, i(&d[1]) as i16, i(&d[2]) as i16]),
                                    None,
                                    on_ground,
                                );
                            }
                            _ => bt.server_update(None, Some((byte(&e["yaw"]), 0)), on_ground),
                        }
                    }
                    // `setOnGround` of the moved entity (its client copy).
                    "entity_move" | "entity_rel" | "entity_look" if watch.is_some() => {
                        let c = piston_carry
                            .entry(e["id"].as_i64().unwrap())
                            .or_insert((false, Default::default()));
                        // The harness's look packet says on the ground.
                        c.0 = e.get("on_ground").is_none_or(b);
                    }
                    "entity_move" | "entity_rel" | "entity_look" | "remove_entity"
                    | "game_mode" => {}
                    "shared_flags" => {
                        let x = ext.as_mut().expect("shared flags need the extended tick");
                        let cur = x.shared_flags(&p);
                        let next = (cur & !(i(&e["clear"]) as u8)) | i(&e["set"]) as u8;
                        x.apply_shared_flags(&mut p, next);
                    }
                    "equip" => {
                        let x = ext.as_mut().expect("equipment needs the extended tick");
                        assert_eq!(e["slot"], "chest");
                        x.elytra = e.get("item").and_then(Value::as_str) == Some("elytra")
                            && i(&e["damage"]) < 431;
                    }
                    // The rocket entity comes with the tick records (tick order, ticking).
                    "firework" => {}
                    "ride" => {
                        let on = e["passengers"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|v| v.as_i64() == Some(1));
                        if on {
                            // Entity.startRiding (every listing starts the ride again): the
                            // standing pose.
                            p.start_riding();
                        }
                        riding = on && (boat.is_some() || cart.is_some() || mount.is_some());
                        if let (Some(m), true) = (mount.as_mut(), e["vehicle"] == 100) {
                            if on {
                                m.board();
                            } else {
                                m.leave();
                            }
                        }
                        if e["vehicle"] == 100 {
                            let list = e["passengers"].as_array().unwrap();
                            boat_list = list.iter().filter_map(Value::as_i64).collect();
                            if let Some(bt) = boat.as_mut() {
                                match list.iter().position(|v| v.as_i64() == Some(1)) {
                                    Some(me) => bt.set_seat(me, list.len()),
                                    None => bt.leave(),
                                }
                            }
                        }
                    }
                    "vehicle_move" if mount.is_some() => {
                        if riding
                            && let Some(reply) = mount.as_mut().unwrap().server_move(
                                f3(&e["pos"]),
                                f32_of(&e["yaw"]),
                                f32_of(&e["pitch"]),
                            )
                        {
                            sent.push(packet_json(&reply));
                        }
                    }
                    "vehicle_move" => {
                        if riding && boat.as_ref().unwrap().controlled() {
                            let b = boat.as_mut().unwrap();
                            let reply = b.server_move(
                                f3(&e["pos"]),
                                f32_of(&e["yaw"]),
                                f32_of(&e["pitch"]),
                            );
                            sent.push(packet_json(&reply));
                        }
                    }
                    "living_flags" => {
                        let x = ext.as_mut().expect("living flags need the extended tick");
                        let cur = if x.spin_attack { 4u8 } else { 0 };
                        let next = (cur & !(i(&e["clear"]) as u8)) | i(&e["set"]) as u8;
                        x.apply_living_flags(next);
                    }
                    "block_action" => {
                        let q = &e["pos"];
                        edits.clear();
                        pistons.block_event(
                            &world,
                            [i(&q[0]), i(&q[1]), i(&q[2])],
                            i(&e["action"]) as u8,
                            i(&e["data"]) as u8,
                            &mut edits,
                        );
                        if pistons.take_unmodelled() {
                            eprintln!("{name}: ends at tick {t} (shape updates not modelled)");
                            return Ok((t - 1) as usize);
                        }
                        for &([x, y, z], st) in &edits {
                            world.set_raw(x, y, z, st.id());
                        }
                    }
                    "world_time" => world_time = e["time"].as_i64().unwrap(),
                    "block_change" => {
                        let q = &e["pos"];
                        let (x, y, z) = (i(&q[0]), i(&q[1]), i(&q[2]));
                        let old = ghast_physics::BlockView::block(&world, x, y, z);
                        let new = v1_16_5::BlockState::from_id(i(&e["raw"]) as u16).unwrap();
                        world.set_raw(x, y, z, new.id());
                        pistons.block_changed([x, y, z], old, new);
                    }
                    // A shulker's face and peek (its boxes are in the tick records; its opening
                    // push needs the progress).
                    "shulker_data" => {
                        let s = shulkers
                            .entry(e["id"].as_i64().unwrap())
                            .or_insert((0, 0, 0.0, 0.0));
                        if e["face"].as_i64().unwrap() >= 0 {
                            s.0 = e["face"].as_i64().unwrap() as u8;
                        }
                        if e["peek"].as_i64().unwrap() >= 0 {
                            s.1 = e["peek"].as_i64().unwrap() as u8;
                        }
                    }
                    other => panic!("unknown event {other}"),
                }
            }
        }
        // A watched mount ticks in its place in the client world's order; nothing it does reads
        // the player but its push (below), so it ticks here.
        let watched_now = watching && !riding && mount.is_some();
        if watched_now {
            let ultrawarm = ext.as_ref().is_some_and(|x| x.ultrawarm);
            v1_16_5::tick_watched(mount.as_mut().unwrap(), &world, ultrawarm);
        }
        let (keys, use_down) = keys_of(input["keys"].as_str().unwrap());
        // The harness's use key clicks the entity under the crosshair first; one that handles
        // the click (an armor stand, a boat) leaves the item unused this tick (`use_entity`,
        // recorded by the oracle).
        let use_entity = input["use_entity"].as_bool() == Some(true);
        // Spectators cannot use items (`interactItem` passes in spectator mode), so the shield
        // is never raised; the physics only sees whether an item is in use.
        // The trident: `TridentItem.use` refuses a riptide trident out of water and rain; the
        // release launches (before the tick, along the tick's rotation).
        let mut launch = false;
        if trident {
            let wet = v1_16_5::in_water_or_rain(&p, &world, raining);
            let can_use = !p.spectator && !use_entity && (riptide == 0 || wet);
            if let Some(held) = use_key.tick(use_down, can_use) {
                launch = riptide > 0 && held >= 10 && wet;
            }
        } else {
            use_key.tick(use_down, !p.spectator && !use_entity && !rocket_hand);
        }
        let using_item = use_key.using;
        let ti = TickInput {
            keys,
            yaw: f32_of(&input["yaw"]),
            pitch: f32_of(&input["pitch"]),
            using_item,
        };
        // The launch happens in the key handling, before any entity ticks: its move up collides
        // with the entities' boxes before their tick.
        if launch {
            let mut pre: Vec<(i64, ghast_physics::math::Aabb)> = Vec::new();
            for e in rec
                .get("entities")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if e.get("player").is_none()
                    && v1_16_5::collides(e["type"].as_str().unwrap())
                    && b(&e["alive"])
                    && b(&e["in_section_pre"])
                    && let Some(bb) = e.get("pre")
                {
                    let order = e.get("query_order").and_then(Value::as_i64);
                    pre.push((order.unwrap_or(i64::MAX), aabb_of(bb)));
                }
            }
            pre.sort_by_key(|c| c.0);
            let boxes: Vec<ghast_physics::math::Aabb> = pre.iter().map(|c| c.1).collect();
            let at = v1_16_5::Surroundings::new().with_entities(&boxes);
            let x = ext.as_mut().unwrap();
            v1_16_5::riptide(&mut p, x, &at, &world, riptide, ti.yaw, ti.pitch);
        }
        // Other entities in the client's tick order: those before the player push it first (with
        // their box after their tick); the player collides with the collidable ones as they are
        // when it ticks; those after it push it after its tick.
        let mut colliders: Vec<(i64, ghast_physics::math::Aabb)> = Vec::new();
        let mut after: Vec<v1_16_5::Pusher> = Vec::new();
        // The id of each pusher in `after`.
        let mut after_ids: Vec<i64> = Vec::new();
        // The ones after the player in tick order: a pusher (index into `after`) or a rocket.
        let mut after_order: Vec<Option<usize>> = Vec::new();
        // Opening shulkers after the player: (place in `after_order`, box, face, open, before).
        let mut after_shulkers: Vec<(usize, ghast_physics::math::Aabb, u8, f32, f32)> = Vec::new();
        if let Some(ents) = rec.get("entities").and_then(Value::as_array) {
            let mut before_player = true;
            // Passengers of the boat tick right after it (`tickPassenger`): they push the player
            // (when it is not in the same boat) at the boat's place in the order, from the seat
            // they had before their tick.
            let mates: Vec<v1_16_5::Pusher> = if riding {
                Vec::new()
            } else {
                mate_pushers(ents, prev_rec, &boat_list)
            };
            for e in ents {
                if e.get("player").is_some() {
                    before_player = false;
                    continue;
                }
                let id = e["id"].as_i64().unwrap();
                let name = e["type"].as_str().unwrap();
                let at_tick = if before_player {
                    b(&e["in_section_post"]).then(|| aabb_of(&e["post"]))
                } else {
                    (b(&e["in_section_pre"]) && e.get("pre").is_some()).then(|| aabb_of(&e["pre"]))
                };
                if v1_16_5::collides(name)
                    && b(&e["alive"])
                    && !(riding && id == 100)
                    && let Some(bb) = at_tick
                {
                    colliders.push((
                        e.get("query_order")
                            .and_then(Value::as_i64)
                            .unwrap_or(i64::MAX),
                        bb,
                    ));
                }
                if name == "firework_rocket" && b(&e["ticks"]) {
                    if before_player {
                        let x = ext.as_ref().expect("rockets need the extended tick");
                        v1_16_5::rocket_boost(
                            &mut p,
                            x,
                            f32_of(&input["yaw"]),
                            f32_of(&input["pitch"]),
                        );
                    } else {
                        after_order.push(None);
                    }
                    continue;
                }
                let spectator = e.get("spectator").and_then(Value::as_bool).unwrap_or(false);
                let score_name = kinds.get(&id).map_or("", |k| k.1.as_str());
                if let Some(kind) = v1_16_5::push_kind(name, living(name))
                    && b(&e["ticks"])
                    && !(riding && id == 100)
                    && !spectator
                    && teams.may_push(score_name, ORACLE_NAME)
                {
                    // A shulker pushes from where its tick began (a piston may have moved it
                    // off its block) before it sits back on its attached block.
                    let pusher = match e.get("pre") {
                        Some(pre) if name == "shulker" && before_player => {
                            let b = aabb_of(pre);
                            let at = [
                                (b.min_x + b.max_x) / 2.0,
                                b.min_y,
                                (b.min_z + b.max_z) / 2.0,
                            ];
                            v1_16_5::Pusher::new(at, b, kind)
                        }
                        _ => v1_16_5::Pusher::new(f3(&e["pos"]), aabb_of(&e["post"]), kind),
                    };
                    if before_player {
                        let push = v1_16_5::push_by_with(&mut p, filed, &world, &pusher);
                        if let (Some(v), true, Some(m)) =
                            (push, id == 100 && watched_now, mount.as_mut())
                        {
                            m.pushed_player(v);
                        }
                    } else {
                        after_order.push(Some(after.len()));
                        after.push(pusher);
                        after_ids.push(id);
                    }
                }
                // The end of a shulker's tick: its opening moves towards the peek and an
                // opening shell moves the player in its new box.
                if name == "shulker" && b(&e["ticks"]) {
                    let s = shulkers.entry(id).or_insert((0, 0, 0.0, 0.0));
                    let g = f32::from(s.1) * 0.01;
                    s.3 = s.2;
                    if s.2 > g {
                        s.2 = (s.2 - 0.05).max(g).min(1.0);
                    } else if s.2 < g {
                        s.2 = (s.2 + 0.05).max(0.0).min(g);
                    }
                    let item = (after_order.len(), aabb_of(&e["post"]), s.0, s.2, s.3);
                    if before_player {
                        let x = ext.as_mut().unwrap_or(&mut scratch_ext);
                        v1_16_5::push_by_opening_shulker(
                            &mut p,
                            x,
                            &v1_16_5::Surroundings::new(),
                            &world,
                            &pistons,
                            &item.1,
                            item.2,
                            item.3,
                            item.4,
                        );
                    } else {
                        after_shulkers.push(item);
                    }
                }
                // The boat's passengers tick right after it (`tickPassenger`).
                if id == 100 && b(&e["ticks"]) {
                    for pusher in &mates {
                        if before_player {
                            v1_16_5::push_by(&mut p, filed, &world, pusher);
                        } else {
                            after_order.push(Some(after.len()));
                            after.push(*pusher);
                            after_ids.push(-1);
                        }
                    }
                }
            }
        }
        colliders.sort_by_key(|c| c.0);
        let colliders: Vec<ghast_physics::math::Aabb> =
            colliders.into_iter().map(|c| c.1).collect();
        // What the riptide spin can touch: every other entity in the client world's entity
        // sections (no spectators), with its box when the player ticks.
        let mut others: Vec<v1_16_5::OtherEntity> = Vec::new();
        if let Some(ents) = rec.get("entities").and_then(Value::as_array) {
            let mut before_player = true;
            for e in ents {
                if e.get("player").is_some() {
                    before_player = false;
                    continue;
                }
                let name = e["type"].as_str().unwrap();
                if e.get("spectator").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                let at_tick = if before_player {
                    b(&e["in_section_post"]).then(|| aabb_of(&e["post"]))
                } else {
                    (b(&e["in_section_pre"]) && e.get("pre").is_some()).then(|| aabb_of(&e["pre"]))
                };
                if let Some(bb) = at_tick {
                    others.push(v1_16_5::OtherEntity::new(bb, living(name)));
                }
            }
        }
        let around = v1_16_5::Surroundings::new()
            .with_entities(&colliders)
            .with_others(&others);
        match &mut ext {
            Some(x) if riding && mount.is_some() => {
                let m = mount.as_mut().unwrap();
                if !v1_16_5::tick_mount(&mut p, x, m, &around, &ti, &world, &mut out) {
                    riding = false;
                    m.leave();
                    let ids: Vec<i64> = rec["entities"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|e| {
                            if e.get("player").is_some() {
                                1
                            } else {
                                e["id"].as_i64().unwrap()
                            }
                        })
                        .collect();
                    let at = |id: i64| ids.iter().position(|&v| v == id);
                    if at(1) > at(100) {
                        v1_16_5::tick_ext(&mut p, x, &around, &ti, &world, &mut out);
                    }
                }
            }
            Some(x) if riding && cart.is_some() => {
                let c = cart.as_mut().unwrap();
                if !v1_16_5::tick_minecart(&mut p, x, c, &around, &ti, &world, &mut out) {
                    riding = false;
                    // Got off: the player ticks in this tick when it comes after the cart.
                    let ids: Vec<i64> = rec["entities"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|e| {
                            if e.get("player").is_some() {
                                1
                            } else {
                                e["id"].as_i64().unwrap()
                            }
                        })
                        .collect();
                    let at = |id: i64| ids.iter().position(|&v| v == id);
                    if at(1) > at(100) {
                        v1_16_5::tick_ext(&mut p, x, &around, &ti, &world, &mut out);
                    }
                }
            }
            Some(x) if !riding && boat.is_some() && boat_ticks_now(rec) => {
                // The boat without the player ticks in the world too, in its place in the order;
                // an empty boat takes the push of the player it touches.
                let ents = rec["entities"].as_array().unwrap();
                let at = |id: i64| {
                    ents.iter().position(|e| {
                        if id == 1 {
                            e.get("player").is_some()
                        } else {
                            e["id"] == id
                        }
                    })
                };
                let bt = boat.as_mut().unwrap();
                let first = at(100) < at(1);
                if first {
                    bt.tick_unridden(&world, x.ultrawarm);
                    if boat_list.is_empty() {
                        bt.pushed_by_player(&p, filed, &world);
                    }
                }
                v1_16_5::tick_ext(&mut p, x, &around, &ti, &world, &mut out);
                if !first {
                    bt.tick_unridden(&world, x.ultrawarm);
                    if boat_list.is_empty() {
                        bt.pushed_by_player(&p, p.pos, &world);
                    }
                }
            }
            Some(x) if riding => {
                // The boat collides with the other boats as they are when it ticks.
                let mut boat_boxes: Vec<ghast_physics::math::Aabb> = Vec::new();
                if let Some(ents) = rec.get("entities").and_then(Value::as_array) {
                    let mut before_boat = true;
                    for e in ents {
                        if e["id"] == 100 {
                            before_boat = false;
                            continue;
                        }
                        if e.get("player").is_some() || e["type"] != "boat" {
                            continue;
                        }
                        let bb = if before_boat {
                            e.get("post")
                        } else {
                            e.get("pre")
                        };
                        if let Some(bb) = bb {
                            boat_boxes.push(aabb_of(bb));
                        }
                    }
                }
                let bt = boat.as_mut().unwrap();
                if !v1_16_5::tick_boat(&mut p, x, bt, &around, &boat_boxes, &ti, &world, &mut out) {
                    riding = false;
                    // The passengers behind the player tick after it got off: they push it.
                    if let Some(me) = boat_list.iter().position(|&v| v == 1) {
                        let ents = rec["entities"].as_array().unwrap();
                        for pusher in mate_pushers(ents, prev_rec, &boat_list[me + 1..]) {
                            v1_16_5::push_by(&mut p, filed, &world, &pusher);
                        }
                    }
                    boat_list.retain(|&v| v != 1);
                    // Got off: the player ticks in this tick when it comes after the boat.
                    let ids: Vec<i64> = rec["entities"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|e| {
                            if e.get("player").is_some() {
                                1
                            } else {
                                e["id"].as_i64().unwrap()
                            }
                        })
                        .collect();
                    let at = |id: i64| ids.iter().position(|&v| v == id);
                    if at(1) > at(100) {
                        // Off the boat: it is solid again (as it is after its tick).
                        let mut with_boat = colliders.clone();
                        with_boat.push(bt.bb);
                        let around = v1_16_5::Surroundings::new()
                            .with_entities(&with_boat)
                            .with_others(&others);
                        // The turn of this tick was clamped while it still rode.
                        let mut ti2 = ti;
                        ti2.yaw = p.yaw;
                        ti2.pitch = p.pitch;
                        v1_16_5::tick_ext(&mut p, x, &around, &ti2, &world, &mut out);
                    }
                }
            }
            Some(x) => v1_16_5::tick_ext(&mut p, x, &around, &ti, &world, &mut out),
            None if watch.is_some() => {
                v1_16_5::tick_player_among_pistons(
                    &mut p,
                    &mut piston_ext,
                    &around,
                    &ti,
                    &world,
                    &pistons,
                    &mut out,
                );
            }
            None => v1_16_5::tick_in(&mut p, &around, &ti, &world, &mut out),
        }
        if trident && use_key.using {
            use_key.held += 1;
        }
        filed = p.pos;
        let shulker_pushes = |at: usize,
                              p: &mut v1_16_5::PlayerState,
                              x: &mut v1_16_5::PlayerExt,
                              pistons: &v1_16_5::Pistons| {
            for s in after_shulkers.iter().filter(|s| s.0 == at) {
                let around = v1_16_5::Surroundings::new().with_entities(&colliders);
                v1_16_5::push_by_opening_shulker(
                    p, x, &around, &world, pistons, &s.1, s.2, s.3, s.4,
                );
            }
        };
        for (at, k) in after_order.iter().enumerate() {
            {
                let x = ext.as_mut().unwrap_or(&mut scratch_ext);
                shulker_pushes(at, &mut p, x, &pistons);
            }
            match k {
                Some(k) => {
                    let push = v1_16_5::push_by_with(&mut p, filed, &world, &after[*k]);
                    if let (Some(v), true, Some(m)) =
                        (push, after_ids[*k] == 100 && watched_now, mount.as_mut())
                    {
                        m.pushed_player(v);
                    }
                }
                None => {
                    let x = ext.as_ref().expect("rockets need the extended tick");
                    let (yaw, pitch) = (p.yaw, p.pitch);
                    v1_16_5::rocket_boost(&mut p, x, yaw, pitch);
                }
            }
        }
        {
            let x = ext.as_mut().unwrap_or(&mut scratch_ext);
            shulker_pushes(after_order.len(), &mut p, x, &pistons);
        }
        // The moving blocks tick after every entity and push the other entities too; the
        // player's piston moves collide with the solid entities as they are then.
        if watch.is_some() {
            let mid = rec
                .get("pistons")
                .and_then(|x| x.get("entities_mid"))
                .and_then(Value::as_array);
            let query: Vec<i64> = rec
                .get("pistons")
                .and_then(|x| x.get("query"))
                .and_then(Value::as_array)
                .map(|q| q.iter().map(|v| v.as_i64().unwrap()).collect())
                .unwrap_or_default();
            // `getOtherEntities` finds the entities in the client world's sections.
            let mut others: Vec<(usize, i64, v1_16_5::PistonEntity)> = Vec::new();
            for e in rec
                .get("entities")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if e.get("player").is_some() || !b(&e["in_section_post"]) {
                    continue;
                }
                let id = e["id"].as_i64().unwrap();
                let ty = e["type"].as_str().unwrap();
                let alive = b(&e["alive"]);
                let lv = living(ty);
                let carry = piston_carry
                    .entry(id)
                    .or_insert((false, Default::default()));
                if ty == "boat" {
                    // The boat's own tick: its cobweb contacts.
                    carry.1.boat_tick(&world, &aabb_of(&e["post"]));
                }
                let m = mid.and_then(|m| m.iter().find(|m| m["id"] == e["id"]));
                let pe = v1_16_5::PistonEntity {
                    bb: aabb_of(&e["post"]),
                    pos: f3(&e["pos"]),
                    on_ground: carry.0,
                    step_height: v1_16_5::step_height(ty, lv),
                    moved: true,
                    collidable: v1_16_5::collides(ty) && alive,
                    pushable: v1_16_5::pushable(ty, lv)
                        && alive
                        && !(lv && v1_16_5::climbing_at(&world, f3(&e["pos"]))),
                    hits_pushable: v1_16_5::hits_pushable(ty),
                    living: lv,
                    section: m
                        .and_then(|m| m.get("section"))
                        .map_or([0; 3], |v| [i(&v[0]), i(&v[1]), i(&v[2])]),
                    carry: carry.1,
                };
                if let Some(m) = m {
                    // The client's own state of the entity, as the oracle saw it.
                    let what = [
                        ("on_ground", Value::Bool(pe.on_ground)),
                        ("step", jf32(pe.step_height)),
                        ("collidable", Value::Bool(pe.collidable)),
                        ("pushable", Value::Bool(pe.pushable)),
                    ];
                    for (k, got) in what {
                        // Floats by their bits.
                        let same = match (&m[k], &got) {
                            (Value::Array(a), Value::Array(b)) => a.get(1) == b.get(1),
                            (a, b) => a == b,
                        };
                        if !same {
                            return Err(mm(
                                t,
                                (
                                    format!("entities_mid {id} {ty} {k}"),
                                    m[k].to_string(),
                                    got.to_string(),
                                ),
                            ));
                        }
                    }
                    if m["piston"] != 0 {
                        continue;
                    }
                }
                let q = query.iter().position(|&v| v == id).unwrap_or(usize::MAX);
                others.push((q, id, pe));
            }
            others.sort_by_key(|c| c.0);
            let player_rank = query
                .iter()
                .position(|&v| v == 1)
                .map_or(others.len(), |at| {
                    others.iter().filter(|c| c.0 < at).count()
                });
            let ids: Vec<i64> = others.iter().map(|c| c.1).collect();
            let mut list: Vec<v1_16_5::PistonEntity> = others.into_iter().map(|c| c.2).collect();
            let around = v1_16_5::Surroundings::new();
            edits.clear();
            pistons.tick_after_entities_among(
                &mut p,
                &mut piston_ext,
                &around,
                &mut list,
                v1_16_5::PlayerPlace {
                    rank: player_rank,
                    // Where its tick left it (cases without the probe do not record it).
                    section: rec["pistons"].get("player_section").map_or(
                        [
                            ghast_physics::math::floor(filed[0]) >> 4,
                            (ghast_physics::math::floor(filed[1]) >> 4).clamp(0, 15),
                            ghast_physics::math::floor(filed[2]) >> 4,
                        ],
                        |v| [i(&v[0]), i(&v[1]), i(&v[2])],
                    ),
                },
                &world,
                world_time,
                &mut edits,
            );
            // Every other entity where the record has it after the tick.
            for (id, o) in ids.iter().zip(&list) {
                piston_carry.insert(*id, (o.on_ground, o.carry));
                let want = full_rec["entities"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|e| e["id"].as_i64() == Some(*id));
                if let Some(w) = want {
                    let got = json!([
                        jf64(o.bb.min_x),
                        jf64(o.bb.min_y),
                        jf64(o.bb.min_z),
                        jf64(o.bb.max_x),
                        jf64(o.bb.max_y),
                        jf64(o.bb.max_z)
                    ]);
                    if let Some(d) = diff(&format!("entity {id} post"), &w["post"], &got) {
                        return Err(mm(t, d));
                    }
                    let got = json!([jf64(o.pos[0]), jf64(o.pos[1]), jf64(o.pos[2])]);
                    if let Some(d) = diff(&format!("entity {id} pos"), &w["pos"], &got) {
                        return Err(mm(t, d));
                    }
                }
            }
            if pistons.take_unmodelled() {
                eprintln!("{name}: ends at tick {t} (shape updates not modelled)");
                return Ok((t - 1) as usize);
            }
            for &([x, y, z], st) in &edits {
                world.set_raw(x, y, z, st.id());
            }
        }
        world_time += 1;
        sent.extend(out.as_slice().iter().map(packet_json));
        if std::env::var_os("GHAST_DEBUG_PISTONS").is_some() {
            eprintln!(
                "t{t} ours pos {:?} vel {:?} og {} sent {:?} {}\n    want {} {} {}",
                p.pos,
                p.vel,
                p.on_ground,
                p.sent.pos,
                p.sent.on_ground,
                rec["state"]["pos"],
                rec["state"]["vel"],
                rec["state"]["sent"]
            );
        }
        if let Some(d) = diff(
            "state",
            &rec["state"],
            &state_json_ext(&p, ext.as_ref(), &world, using_item),
        ) {
            return Err(mm(t, d));
        }
        if let (Some(want), Some(w)) = (rec.get("pistons"), watch.as_ref()) {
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
            let mut got = json!({"moving": moving, "changes": changes});
            let sorted;
            let want = if want.get("lids").is_some() {
                // Compared by position: vanilla ticks the block entities in the client world's
                // list order (chunk data order), the model in event order.
                let mut want_lids = want["lids"].as_array().unwrap().clone();
                want_lids.sort_by_key(|l| l["pos"].to_string());
                let mut w = want.clone();
                w["lids"] = Value::Array(want_lids);
                sorted = w;
                &sorted
            } else {
                want
            };
            if want.get("lids").is_some() {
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
            }
            // The entity snapshot is replay input, not a result.
            if let Some(m) = want.get("entities_mid") {
                got["entities_mid"] = m.clone();
            }
            for k in ["query", "player_section"] {
                if let Some(m) = want.get(k) {
                    got[k] = m.clone();
                }
            }
            if let Some(d) = diff("pistons", want, &got) {
                if std::env::var_os("GHAST_DEBUG_PISTONS").is_some() {
                    eprintln!("ours {got}\nwant {want}");
                }
                return Err(mm(t, d));
            }
        }
        let mount_rec = if riding {
            rec.get("vehicle").map(|w| ("vehicle", w))
        } else if watching {
            rec.get("watched").map(|w| ("watched", w))
        } else {
            None
        };
        if let (Some((key, want)), Some(m)) = (mount_rec, &mount) {
            let x = ext.as_ref().unwrap();
            let mut got = json!({
                "id": 100, "type": want["type"],
                "pos": [jf64(m.pos[0]), jf64(m.pos[1]), jf64(m.pos[2])],
                "vel": [jf64(m.vel[0]), jf64(m.vel[1]), jf64(m.vel[2])],
                "yaw": jf32(m.yaw), "pitch": jf32(m.pitch),
                "body_yaw": jf32(m.body_yaw), "head_yaw": jf32(m.head_yaw),
                "bb": [jf64(m.bb.min_x), jf64(m.bb.min_y), jf64(m.bb.min_z),
                       jf64(m.bb.max_x), jf64(m.bb.max_y), jf64(m.bb.max_z)],
                "on_ground": m.on_ground,
                "horizontal_collision": m.horizontal_collision,
                "vertical_collision": m.vertical_collision,
                "fall_distance": jf32(m.fall_distance),
                "touching_water": m.touching_water,
                "step_height": jf32(m.step_height),
                "flying_speed": jf32(m.flying_speed),
                "movement_speed": jf32(m.movement_speed),
                "limb_distance": jf32(m.limb_distance),
                "limb_angle": jf32(m.limb_angle),
                "controlled": m.controlled(),
                "lerp_steps": m.interpolation_steps(),
                "rider_jump": [x.mount_jump_ticks, jf32(x.mount_jump_bar())],
            });
            if want.get("horse").is_some() {
                let h = m.horse();
                got["horse"] = json!({
                    "jump_strength": jf32(h.jump_strength), "in_air": h.in_air,
                    "jumping": h.jumping, "angry": h.angry, "angry_ticks": h.angry_ticks,
                    "angry_progress": jf32(h.angry_progress),
                    "last_angry_progress": jf32(h.last_angry_progress),
                });
            }
            if want.get("boost").is_some() {
                let (boosted, ticks, time) = m.boost_state();
                got["boost"] = json!({"boosted": boosted, "ticks": ticks, "time": time});
            }
            if want.get("cold").is_some() {
                got["cold"] = json!(m.cold());
            }
            if want.get("head_steps").is_some() {
                got["head_steps"] = json!(m.head_steps());
            }
            if let Some(d) = diff(key, want, &got) {
                return Err(mm(t, d));
            }
        }
        if let (true, Some(want), Some(c)) = (riding, rec.get("vehicle"), &cart) {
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
        if let (true, Some(want), Some(bt)) = (riding, rec.get("vehicle"), &boat) {
            let got = json!({
                "pos": [jf64(bt.pos[0]), jf64(bt.pos[1]), jf64(bt.pos[2])],
                "vel": [jf64(bt.vel[0]), jf64(bt.vel[1]), jf64(bt.vel[2])],
                "yaw": jf32(bt.yaw),
                "input": bt.input(),
                "paddle": bt.paddles(),
            });
            let want = json!({
                "pos": want["pos"], "vel": want["vel"], "yaw": want["yaw"],
                "input": want["input"], "paddle": want["paddle"],
            });
            if let Some(d) = diff("vehicle", &want, &got) {
                return Err(mm(t, d));
            }
        }
        if let (true, Some(want), Some(x)) = (glide_case, rec.get("ext"), &ext) {
            let got = json!({
                "fall_flying": x.fall_flying,
                "shared_flags": i(&want["shared_flags"]) as u8 & !0x98 | x.shared_flags(&p),
            });
            if let Some(d) = diff("ext", want, &got) {
                return Err(mm(t, d));
            }
        } else if let (Some(want), Some(x)) = (rec.get("ext"), &ext) {
            let got = json!({
                "riptide_ticks": x.riptide_ticks,
                "spin_attack": x.spin_attack,
                "living_flags": want["living_flags"],
                "item_use_time": if use_key.using { json!(use_key.held) } else { json!(0) },
            });
            if let Some(d) = diff("ext", want, &got) {
                return Err(mm(t, d));
            }
        }
        let expected: Vec<Value> = rec["packets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| {
                let n = p["name"].as_str().unwrap_or("");
                MOVEMENT_PACKETS.contains(&n)
                    || matches!(n, "steer_vehicle" | "vehicle_move" | "steer_boat")
            })
            .cloned()
            .collect();
        if let Some(d) = diff("packets", &Value::Array(expected), &Value::Array(sent)) {
            return Err(mm(t, d));
        }
    }
    Ok(case.ticks.len() - 1)
}

/// The pushes of the boat's other passengers on a player that is not in it, in their seat
/// order: each from where it was before its tick (`tickRiding` moves it to its seat after).
fn mate_pushers(ents: &[Value], prev: &Value, boat_list: &[i64]) -> Vec<v1_16_5::Pusher> {
    let mut v = Vec::new();
    for &id in boat_list.iter().filter(|&&id| id != 1) {
        let Some(e) = ents.iter().find(|e| e["id"] == id) else {
            continue;
        };
        let name = e["type"].as_str().unwrap();
        if let (Some(kind), Some(pre)) = (v1_16_5::push_kind(name, living(name)), e.get("pre")) {
            let bb = aabb_of(pre);
            let at = prev
                .get("entities")
                .and_then(Value::as_array)
                .and_then(|l| l.iter().find(|e| e["id"] == id))
                .and_then(|e| e.get("pos"))
                .map_or(
                    [
                        (bb.min_x + bb.max_x) / 2.0,
                        bb.min_y,
                        (bb.min_z + bb.max_z) / 2.0,
                    ],
                    f3,
                );
            v.push(v1_16_5::Pusher::new(at, bb, kind));
        }
    }
    v
}

/// The boat (entity 100) ticks in the client world this tick.
fn boat_ticks_now(rec: &Value) -> bool {
    rec.get("entities")
        .and_then(Value::as_array)
        .is_some_and(|l| l.iter().any(|e| e["id"] == 100 && b(&e["ticks"])))
}

/// Raw states of the watched region in the oracle's order (x, then y, then z).
fn watch_snapshot(world: &v1_16_5::MemoryWorld, w: &[i32]) -> Vec<u16> {
    let mut v = Vec::new();
    for x in w[0]..=w[3] {
        for y in w[1]..=w[4] {
            for z in w[2]..=w[5] {
                v.push(ghast_physics::BlockView::block(world, x, y, z).id());
            }
        }
    }
    v
}

/// Replays every case of a 1.16.5 file.
pub fn replay_file(path: &std::path::Path) -> super::Summary {
    let mut s = super::Summary::default();
    for case in super::cases(path) {
        // Pistons around the riding player (`piston_ride_*`): the vehicle, the pushes of the
        // other entities and the flags are the engine's (its replay of this file runs them).
        if case.header["name"]
            .as_str()
            .is_some_and(|n| n.starts_with("piston_ride_"))
        {
            continue;
        }
        s.cases += 1;
        match replay(&case) {
            Ok(n) => s.ticks += n,
            Err(m) => s.failures.push(m),
        }
    }
    s
}
