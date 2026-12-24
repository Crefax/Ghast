//! 26.1 golden replay (format: `oracle/README.md`, section "26.1").

use ghast_physics::modern::{
    self, AttributeKind, ClientInput, Dimensions, Effects, ModernMemoryWorld, ModifierId,
    PlayerExt, PlayerState, Pose, Rules, SentState, V26_1,
};
use ghast_physics::{Abilities, Keys, Packet, Packets, TickInput};
use serde_json::{Value, json};

use super::{Case, Mismatch, b, diff, f3, f32_of, f64_of, i, jf32, jf64, keys_of};

/// A modern row the replay runs: its rules and its empty world (the fill ids are its own).
pub trait Row: Rules {
    /// An empty world of this row's block states.
    fn empty_world() -> ModernMemoryWorld<Self::State>;
    /// The state string of a raw id (`minecraft:name[props]`), `None` for an unknown id.
    fn state_name(raw: u16) -> Option<String>;
}

impl Row for V26_1 {
    fn empty_world() -> ModernMemoryWorld<Self::State> {
        modern::memory_world_26_1()
    }
    fn state_name(raw: u16) -> Option<String> {
        ghast_data::v26_1::BlockState::from_id(raw).map(|s| s.to_string())
    }
}

#[cfg(feature = "v26_2")]
impl Row for modern::V26_2 {
    fn empty_world() -> ModernMemoryWorld<Self::State> {
        modern::memory_world_26_2()
    }
    fn state_name(raw: u16) -> Option<String> {
        ghast_data::v26_2::BlockState::from_id(raw).map(|s| s.to_string())
    }
}

#[cfg(feature = "v26_3")]
impl Row for modern::V26_3 {
    fn empty_world() -> ModernMemoryWorld<Self::State> {
        modern::memory_world_26_3()
    }
    fn state_name(raw: u16) -> Option<String> {
        ghast_data::v26_3::BlockState::from_id(raw).map(|s| s.to_string())
    }
}

#[cfg(feature = "v26_4")]
impl Row for modern::V26_4 {
    fn empty_world() -> ModernMemoryWorld<Self::State> {
        modern::memory_world_26_4()
    }
    fn state_name(raw: u16) -> Option<String> {
        ghast_data::v26_4::BlockState::from_id(raw).map(|s| s.to_string())
    }
}

/// The case's world: fills of the row's global state ids inside the loaded chunk rectangles.
pub fn world_of<R: Row>(header: &Value) -> ModernMemoryWorld<R::State> {
    let mut w = R::empty_world();
    // The fill ids are the version's global palette: check them against the recorded names.
    if let Some(states) = header.get("states").and_then(Value::as_object) {
        for (id, name) in states {
            let got = R::state_name(id.parse().unwrap());
            assert_eq!(got.as_deref(), name.as_str(), "state id {id}");
        }
    }
    for r in header["loaded_chunks"].as_array().unwrap() {
        let r: Vec<i32> = r.as_array().unwrap().iter().map(i).collect();
        w.load_chunks(r[0], r[1], r[2], r[3]);
    }
    for f in header["fills"].as_array().unwrap() {
        let f: Vec<i32> = f.as_array().unwrap().iter().map(i).collect();
        w.fill_raw([f[0], f[1], f[2]], [f[3], f[4], f[5]], f[6] as u16);
    }
    if let Some(bd) = header.get("border") {
        w.set_border(ghast_physics::WorldBorder {
            center_x: f64_of(&bd["center"][0]),
            center_z: f64_of(&bd["center"][1]),
            size: f64_of(&bd["size"]),
        });
    }
    w
}

fn pose_of(s: &str) -> Pose {
    match s {
        "standing" => Pose::Standing,
        "crouching" => Pose::Crouching,
        "swimming" => Pose::Swimming,
        "fall_flying" => Pose::FallFlying,
        "spin_attack" => Pose::SpinAttack,
        "sleeping" => Pose::Sleeping,
        "dying" => Pose::Dying,
        other => panic!("pose {other}"),
    }
}

fn pose_name(p: Pose) -> &'static str {
    match p {
        Pose::Standing => "standing",
        Pose::Crouching => "crouching",
        Pose::Swimming => "swimming",
        Pose::FallFlying => "fall_flying",
        Pose::SpinAttack => "spin_attack",
        Pose::Sleeping => "sleeping",
        Pose::Dying => "dying",
        other => panic!("a pose this harness has no name for: {other:?}"),
    }
}

/// Effects from `[[26.1 registry id, amplifier, ...], …]`.
fn effects_of(list: &Value) -> Effects {
    let mut e = Effects::default();
    for x in list.as_array().unwrap() {
        match (i(&x[0]), i(&x[1])) {
            (7, a) => e.jump_boost = Some(a),
            (14, _) => e.blindness = true,
            (24, a) => e.levitation = Some(a),
            (27, _) => e.slow_falling = true,
            (29, _) => e.dolphins_grace = true,
            (36, _) => e.weaving = true,
            // Effects that do not change the client's movement (40: 26.4's freezing, which slows
            // through the server's `powder_snow` speed modifier).
            (
                0 | 1 | 2 | 3 | 4 | 5 | 6 | 8..=13 | 15..=23 | 25 | 26 | 28 | 30..=35 | 37..=40,
                _,
            ) => {}
            (id, _) => panic!("effect {id} not modelled"),
        }
    }
    e
}

fn keys_json(k: &Keys) -> Value {
    json!({"forward": k.forward, "backward": k.back, "left": k.left, "right": k.right,
        "jump": k.jump, "shift": k.sneak, "sprint": k.sprint})
}

fn keys_from(v: &Value) -> Keys {
    Keys {
        forward: b(&v["forward"]),
        back: b(&v["backward"]),
        left: b(&v["left"]),
        right: b(&v["right"]),
        jump: b(&v["jump"]),
        sneak: b(&v["shift"]),
        sprint: b(&v["sprint"]),
    }
}

/// The modifier id a scenario UUID becomes (the sprint UUID keeps vanilla's id).
fn modifier_id(uuid: &str) -> ModifierId {
    if uuid == "662a6b8d-da3e-4c1c-8813-96ea6097278d" {
        modern::sprinting_id()
    } else {
        ModifierId::new(&format!("oracle:{uuid}"))
    }
}

/// Player state from the tick-0 record plus header-only data.
pub fn player_of(header: &Value, t0: &Value) -> PlayerState {
    let s = &t0["state"];
    let setup = &header["setup"];
    let bb = &s["bb"];
    let mut p = PlayerState::new(f3(&s["pos"]), f32_of(&s["yaw"]), f32_of(&s["pitch"]));
    p.pose = pose_of(s["pose"].as_str().unwrap());
    p.dims = Dimensions {
        width: f32_of(&s["width"]),
        height: f32_of(&s["height"]),
        eye_height: f32_of(&s["eye_height"]),
    };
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
    p.minor_horizontal_collision = b(&s["minor_horizontal_collision"]);
    p.vertical_collision = b(&s["vertical_collision"]);
    p.vertical_collision_below = b(&s["vertical_collision_below"]);
    p.fall_distance = f64_of(&s["fall_distance"]);
    p.stuck_multiplier = f3(&s["movement_multiplier"]);
    p.supporting_block = s["supporting_block"]
        .as_array()
        .map(|a| [i(&a[0]), i(&a[1]), i(&a[2])]);
    p.on_ground_no_blocks = b(&s["on_ground_no_blocks"]);
    p.touching_water = b(&s["touching_water"]);
    p.was_underwater = b(&s["submerged_in_water"]);
    p.eye_in_water = s["submerged_fluid"] == "water";
    p.eye_in_lava = s["submerged_fluid"] == "lava";
    p.water_height = f64_of(&s["water_height"]);
    p.lava_height = f64_of(&s["lava_height"]);
    p.in_powder_snow = b(&s["in_powder_snow"]);
    p.was_in_powder_snow = b(&s["was_in_powder_snow"]);
    p.first_tick = b(&s["first_update"]);
    p.swimming = b(&s["swimming"]);
    p.sprinting = b(&s["sprinting"]);
    p.crouching = b(&s["in_sneaking_pose"]);
    p.abilities = Abilities {
        invulnerable: b(&s["invulnerable"]),
        flying: b(&s["flying"]),
        allow_flying: b(&s["allow_flying"]),
        creative: b(&s["creative"]),
        fly_speed: f32_of(&s["fly_speed"]),
        walk_speed: f32_of(&s["walk_speed"]),
    };
    p.spectator = setup["game_mode"] == "spectator";
    p.no_physics = b(&s["no_clip"]);
    p.no_jump_delay = i(&s["jump_cooldown"]);
    p.jumping = b(&s["jumping"]);
    p.zza = f32_of(&s["forward_speed"]);
    p.xxa = f32_of(&s["sideways_speed"]);
    p.jump_trigger_time = i(&s["fly_toggle_timer"]);
    p.sprint_trigger_time = i(&s["sprint_toggle_timer"]);
    p.auto_jump_enabled = b(&s["auto_jump_enabled"]);
    p.auto_jump_time = i(&s["ticks_to_next_autojump"]);
    p.food_level = i(&s["food_level"]);
    p.age = i(&s["age"]);
    let inp = &s["input"];
    p.input = ClientInput {
        keys: keys_from(&inp["keys"]),
        move_vector: [
            f32_of(&inp["move_vector"][0]),
            f32_of(&inp["move_vector"][1]),
        ],
    };
    let sent = &s["sent"];
    p.sent = SentState {
        pos: f3(&sent["pos"]),
        yaw: f32_of(&sent["yaw"]),
        pitch: f32_of(&sent["pitch"]),
        on_ground: b(&sent["on_ground"]),
        horizontal_collision: b(&sent["horizontal_collision"]),
        sprinting: b(&sent["sprinting"]),
        position_reminder: i(&sent["ticks_since_pos"]),
        input: keys_from(&sent["input"]),
    };
    // Attributes. Movement speed is rebuilt as the setup packet sent it (base + oracle modifiers +
    // the scenario's movement_speed modifiers, then the client's sprint modifier); the others only
    // ever change at setup, so their recorded value is used as the base.
    let attrs = &s["attributes"];
    for (name, kind) in [
        ("step_height", AttributeKind::StepHeight),
        ("gravity", AttributeKind::Gravity),
        ("jump_strength", AttributeKind::JumpStrength),
        ("sneaking_speed", AttributeKind::SneakingSpeed),
        ("movement_efficiency", AttributeKind::MovementEfficiency),
        (
            "water_movement_efficiency",
            AttributeKind::WaterMovementEfficiency,
        ),
        ("scale", AttributeKind::Scale),
        ("safe_fall_distance", AttributeKind::SafeFallDistance),
    ] {
        p.apply_attribute(kind, f64_of(&attrs[name]), &[]);
    }
    // The setup attributes packet marked scale dirty when it carried scale: the first tick's
    // refreshDirtyAttributes then rebuilds the box.
    p.scale_dirty = setup["attribute_bases"].get("minecraft:scale").is_some()
        || setup["attribute_modifiers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m[0] == "minecraft:scale");
    let mut mods: Vec<(ModifierId, f64, u8)> = Vec::new();
    for (k, m) in setup["speed_modifiers"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        mods.push((
            ModifierId::new(&format!("oracle:speed_{k}")),
            f64_of(&m[0]),
            i(&m[1]) as u8,
        ));
    }
    p.apply_attribute(
        AttributeKind::MovementSpeed,
        f64_of(&setup["movement_speed_base"]),
        &mods,
    );
    let speed_extra: Vec<&Value> = setup["attribute_modifiers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m[0] == "minecraft:movement_speed")
        .collect();
    let speed_base = setup["attribute_bases"].get("minecraft:movement_speed");
    if !speed_extra.is_empty() || speed_base.is_some() {
        let base = speed_base.map_or(f64::from(0.1f32), f64_of);
        let extra: Vec<(ModifierId, f64, u8)> = speed_extra
            .iter()
            .map(|m| {
                (
                    ModifierId::new(m[1].as_str().unwrap()),
                    f64_of(&m[2]),
                    i(&m[3]) as u8,
                )
            })
            .collect();
        p.apply_attribute(AttributeKind::MovementSpeed, base, &extra);
    }
    if p.sprinting {
        p.set_sprinting(true);
    }
    p.effects = effects_of(&setup["effects"]);
    p.options.auto_jump = setup["auto_jump"].as_bool().unwrap_or(false);
    if let Some(w) = setup.get("sprint_window").and_then(Value::as_i64) {
        p.options.sprint_window = w as i32;
    }
    p.leather_boots = setup
        .get("leather_boots")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(u) = setup.get("use_effects") {
        p.use_effects = modern::UseEffects {
            can_sprint: b(&u["can_sprint"]),
            speed_multiplier: f32_of(&u["speed_multiplier"]),
        };
    }
    p
}

/// The extension state from the header's `setup.ext` and the tick-0 record.
pub fn ext_of(header: &Value, t0: &Value) -> PlayerExt {
    let mut x = PlayerExt::default();
    if let Some(e) = header["setup"].get("ext") {
        x.glider = glider(e.get("chest"), e.get("chest_damage"));
        x.rocket_arm_left = e.get("left_handed").is_some_and(b);
    }
    x.fall_flying = b(&t0["state"]["fall_flying"]);
    // 26.2 movement attributes (recorded where the version has them; setup-only, like the others).
    for name in ["friction_modifier", "air_drag_modifier", "bounciness"] {
        if let Some(v) = t0["state"]["attributes"].get(name) {
            x.attributes
                .get_mut(name)
                .unwrap()
                .apply_packet(f64_of(v), &[]);
        }
    }
    x
}

/// `canGlideUsing` of a chest item: an elytra whose next damage does not break it (max 432).
fn glider(item: Option<&Value>, damage: Option<&Value>) -> bool {
    item.and_then(Value::as_str) == Some("elytra") && damage.map_or(0, i) < 431
}

/// The state in the oracle's 26.1 record layout.
pub fn state_json<R: Row>(
    p: &PlayerState,
    w: &ModernMemoryWorld<R::State>,
    using_item: bool,
) -> Value {
    state_json_ext::<R>(p, &PlayerExt::default(), w, using_item)
}

/// [`state_json`] with the extension state.
pub fn state_json_ext<R: Row>(
    p: &PlayerState,
    x: &PlayerExt,
    w: &ModernMemoryWorld<R::State>,
    using_item: bool,
) -> Value {
    let bb = p.bb;
    let a = &p.attributes;
    let fly = if p.abilities.flying {
        if p.sprinting {
            p.abilities.fly_speed * 2.0
        } else {
            p.abilities.fly_speed
        }
    } else if p.sprinting {
        0.025_999_999
    } else {
        0.02
    };
    json!({
        "pos": [jf64(p.pos[0]), jf64(p.pos[1]), jf64(p.pos[2])],
        "bb": [jf64(bb.min_x), jf64(bb.min_y), jf64(bb.min_z), jf64(bb.max_x), jf64(bb.max_y), jf64(bb.max_z)],
        "vel": [jf64(p.vel[0]), jf64(p.vel[1]), jf64(p.vel[2])],
        "yaw": jf32(p.yaw),
        "pitch": jf32(p.pitch),
        "on_ground": p.on_ground,
        "horizontal_collision": p.horizontal_collision,
        "minor_horizontal_collision": p.minor_horizontal_collision,
        "vertical_collision": p.vertical_collision,
        "vertical_collision_below": p.vertical_collision_below,
        "velocity_modified": false,
        "fall_distance": jf64(p.fall_distance),
        "movement_multiplier": [jf64(p.stuck_multiplier[0]), jf64(p.stuck_multiplier[1]), jf64(p.stuck_multiplier[2])],
        "supporting_block": match p.supporting_block { Some(s) => json!(s), None => Value::Null },
        "on_ground_no_blocks": p.on_ground_no_blocks,
        "pose": pose_name(p.pose),
        "width": jf32(p.dims.width),
        "height": jf32(p.dims.height),
        "eye_height": jf32(p.dims.eye_height),
        "touching_water": p.touching_water,
        "submerged_in_water": p.is_underwater(),
        "submerged_fluid": if p.eye_in_water { json!("water") } else if p.eye_in_lava { json!("lava") } else { Value::Null },
        "water_height": jf64(p.water_height),
        "lava_height": jf64(p.lava_height),
        "in_lava": p.in_lava(),
        "in_powder_snow": p.in_powder_snow,
        "was_in_powder_snow": p.was_in_powder_snow,
        "first_update": p.first_tick,
        "climbing": modern::on_climbable_ext::<R, _>(p, x, w),
        "swimming": p.is_swimming(),
        "sprinting": p.sprinting,
        "sneaking": p.shift(),
        "in_sneaking_pose": p.crouching,
        "visually_crawling": x.visually_crawling(p),
        "fall_flying": x.fall_flying,
        "using_item": using_item,
        "no_clip": p.no_physics,
        "step_height": jf32(p.step_height()),
        "flying": p.abilities.flying,
        "allow_flying": p.abilities.allow_flying,
        "creative": p.abilities.creative,
        "invulnerable": p.abilities.invulnerable,
        "fly_speed": jf32(p.abilities.fly_speed),
        "walk_speed": jf32(p.abilities.walk_speed),
        "jump_cooldown": p.no_jump_delay,
        "jumping": p.jumping,
        "forward_speed": jf32(p.zza),
        "sideways_speed": jf32(p.xxa),
        "upward_speed": jf32(0.0),
        "flying_speed": jf32(fly),
        "movement_speed": jf32(p.speed()),
        "attributes": {
            "movement_speed": jf64(a.movement_speed.value()),
            "step_height": jf64(a.step_height.value()),
            "gravity": jf64(a.gravity.value()),
            "jump_strength": jf64(a.jump_strength.value()),
            "sneaking_speed": jf64(a.sneaking_speed.value()),
            "movement_efficiency": jf64(a.movement_efficiency.value()),
            "water_movement_efficiency": jf64(a.water_movement_efficiency.value()),
            "scale": jf64(a.scale.value()),
            "safe_fall_distance": jf64(a.safe_fall_distance.value()),
            // 26.2 (compared only where the oracle records them).
            "friction_modifier": jf64(x.attributes.friction_modifier.value()),
            "air_drag_modifier": jf64(x.attributes.air_drag_modifier.value()),
            "bounciness": jf64(x.attributes.bounciness.value()),
        },
        "movement_speed_attr": jf64(p.movement_speed()),
        "last_block_pos": null,
        "fly_toggle_timer": p.jump_trigger_time,
        "sprint_toggle_timer": p.sprint_trigger_time,
        "auto_jump_enabled": p.auto_jump_enabled,
        "ticks_to_next_autojump": p.auto_jump_time,
        "food_level": p.food_level,
        "age": p.age,
        "input": {
            "move_vector": [jf32(p.input.move_vector[0]), jf32(p.input.move_vector[1])],
            "keys": keys_json(&p.input.keys),
        },
        "sent": {
            "pos": [jf64(p.sent.pos[0]), jf64(p.sent.pos[1]), jf64(p.sent.pos[2])],
            "yaw": jf32(p.sent.yaw),
            "pitch": jf32(p.sent.pitch),
            "on_ground": p.sent.on_ground,
            "horizontal_collision": p.sent.horizontal_collision,
            "sprinting": p.sent.sprinting,
            "ticks_since_pos": p.sent.position_reminder,
            "input": keys_json(&p.sent.input),
        },
    })
}

/// A packet in the oracle's 26.1 record layout.
pub fn packet_json(p: &Packet) -> Value {
    match *p {
        Packet::StartSprinting => {
            json!({"name": "entity_action", "action": 1, "action_name": "start_sprinting"})
        }
        Packet::StopSprinting => {
            json!({"name": "entity_action", "action": 2, "action_name": "stop_sprinting"})
        }
        Packet::Abilities(a) => json!({"name": "abilities", "flying": a.flying}),
        Packet::PlayerInput(k) => json!({"name": "player_input", "input": keys_json(&k)}),
        Packet::PlayerLoaded => json!({"name": "player_loaded"}),
        Packet::StartFallFlying => {
            json!({"name": "entity_action", "action": 6, "action_name": "start_fall_flying"})
        }
        Packet::Move {
            pos,
            look,
            on_ground,
            horizontal_collision,
        } => {
            let name = match (pos.is_some(), look.is_some()) {
                (true, true) => "position_look",
                (true, false) => "position",
                (false, true) => "look",
                (false, false) => "flying",
            };
            let mut v = json!({"name": name});
            if let Some(p) = pos {
                v["pos"] = json!([jf64(p[0]), jf64(p[1]), jf64(p[2])]);
            }
            if let Some((y, pi)) = look {
                v["yaw"] = jf32(y);
                v["pitch"] = jf32(pi);
            }
            v["on_ground"] = json!(on_ground);
            v["horizontal_collision"] = json!(horizontal_collision);
            v
        }
        Packet::MoveVehicle {
            pos,
            yaw,
            pitch,
            on_ground,
        } => json!({"name": "vehicle_move", "pos": [jf64(pos[0]), jf64(pos[1]), jf64(pos[2])],
            "yaw": jf32(yaw), "pitch": jf32(pitch), "on_ground": on_ground}),
        Packet::PaddleBoat { left, right } => {
            json!({"name": "steer_boat", "left": left, "right": right})
        }
        Packet::StartRidingJump { strength } => json!({"name": "entity_action", "action": 3,
            "action_name": "start_riding_jump", "data": strength}),
        other => unimplemented!("{other:?}"),
    }
}

fn status_name(s: Option<modern::BoatStatus>) -> Value {
    match s {
        None => Value::Null,
        Some(modern::BoatStatus::InWater) => json!("in_water"),
        Some(modern::BoatStatus::UnderWater) => json!("under_water"),
        Some(modern::BoatStatus::UnderFlowingWater) => json!("under_flowing_water"),
        Some(modern::BoatStatus::OnLand) => json!("on_land"),
        Some(modern::BoatStatus::InAir) => json!("in_air"),
        Some(other) => panic!("{other:?}"),
    }
}

/// The oracle's `vehicle` record of a boat.
pub fn boat_json(id: i64, ty: &str, bt: &modern::Boat) -> Value {
    let [x, y, z] = bt.pos();
    let v = bt.vel();
    let bb = bt.bounding_box();
    let [l, r, u, d] = bt.input();
    let [pl, pr] = bt.paddles();
    json!({
        "id": id, "type": ty,
        "pos": [jf64(x), jf64(y), jf64(z)],
        "vel": [jf64(v[0]), jf64(v[1]), jf64(v[2])],
        "yaw": jf32(bt.yaw()), "pitch": jf32(bt.pitch()),
        "bb": [jf64(bb.min_x), jf64(bb.min_y), jf64(bb.min_z), jf64(bb.max_x), jf64(bb.max_y), jf64(bb.max_z)],
        "on_ground": bt.on_ground(), "horizontal_collision": bt.horizontal_collision(),
        "vertical_collision": bt.vertical_collision(),
        "fall_distance": jf64(bt.fall_distance()),
        "status": status_name(bt.status()), "old_status": status_name(bt.old_status()),
        "delta_rotation": jf32(bt.delta_rotation()),
        "out_of_control": jf32(bt.out_of_control_ticks()),
        "water_level": jf64(bt.water_level()),
        "land_friction": jf32(bt.land_friction()),
        "last_yd": jf64(bt.last_yd()),
        "input": [l, r, u, d],
        "paddle": [pl, pr],
        "interpolating": false,
        "seat": bt.seat(), "passengers": bt.passenger_count(),
    })
}

/// The oracle's `vehicle` record of a living mount (`Mounts.record`).
pub fn mount_json(id: i64, ty: &str, mt: &modern::Mount, x: &PlayerExt) -> Value {
    let e = mt.entity();
    let [px, py, pz] = mt.pos();
    let v = mt.vel();
    let bb = mt.bounding_box();
    let mm = e.stuck_multiplier;
    let (anim, anim_o) = mt.stand_anim();
    let (ticks, scale) = x.jump_riding();
    json!({
        "id": id, "type": ty, "living": true,
        "pos": [jf64(px), jf64(py), jf64(pz)],
        "vel": [jf64(v[0]), jf64(v[1]), jf64(v[2])],
        "yaw": jf32(mt.yaw()), "pitch": jf32(mt.pitch()),
        "bb": [jf64(bb.min_x), jf64(bb.min_y), jf64(bb.min_z), jf64(bb.max_x), jf64(bb.max_y), jf64(bb.max_z)],
        "on_ground": mt.on_ground(), "horizontal_collision": mt.horizontal_collision(),
        "vertical_collision": mt.vertical_collision(),
        "fall_distance": jf64(mt.fall_distance()),
        "movement_multiplier": [jf64(mm[0]), jf64(mm[1]), jf64(mm[2])],
        "supporting_block": e.supporting_block.map_or(Value::Null, |b| json!(b)),
        "touching_water": e.touching_water, "in_lava": e.in_lava(),
        "water_height": jf64(e.water_height), "lava_height": jf64(e.lava_height),
        "jump_cooldown": e.no_jump_delay, "jumping": false,
        "speed": jf32(mt.speed()),
        "step_height": jf32(if mt.controlled() { e.step_height().max(1.0) } else { e.step_height() }),
        "controlled": mt.controlled(), "authoritative": mt.controlled(), "interpolating": false,
        "horse_flags": mt.horse_flags(),
        "jump_pending": jf32(mt.jump_pending()),
        "allow_stand_sliding": mt.allow_stand_sliding(),
        "stand_counter": mt.stand_counter(),
        "stand_anim": jf32(anim), "stand_anim_o": jf32(anim_o),
        "jump_riding_ticks": ticks, "jump_riding_scale": jf32(scale),
        "boosting": mt.boost().0, "boost_time": mt.boost().1,
        "suffocating": mt.suffocating(),
        "walk_speed": jf32(mt.walk_animation().0), "walk_pos": jf32(mt.walk_animation().1),
        "movement_speed": jf64(e.attributes.movement_speed.value()),
        // MountsCamel.record
        "camel_dash_cooldown": mt.camel().0, "camel_dashing": mt.camel().1, "sitting_pose": mt.camel().2,
        "last_pose_tick": mt.camel().3, "game_time": mt.camel().4, "refuse_to_move": mt.camel().5,
        "eye_height": jf32(e.dims.eye_height),
        // MountsFly.record (happy ghast)
        "harnessed": mt.saddled(), "stays_still": mt.stays_still(), "seat": mt.seat(),
        // MountsCamel.record (MountsSeat)
        "passengers": mt.passenger_count(),
        // MountsFly.record (nautilus)
        "saddled": mt.nautilus_saddled(), "tame": mt.horse_flags() & 4 != 0,
        "dash": mt.dash().0, "dash_cooldown": mt.dash().1,
    })
}

/// An add-entity packet's rotation byte, decoded (`Mth.packDegrees` / `unpackDegrees`).
fn angle_byte(deg: f32) -> f32 {
    let b = (deg * 256.0 / 360.0).floor() as i32 as i8;
    (f32::from(i16::from(b)) * 360.0) / 256.0
}

/// Packet names ghast-physics produces for 26.1.
pub const PACKETS_26: [&str; 10] = [
    "vehicle_move",
    "steer_boat",
    "player_loaded",
    "entity_action",
    "abilities",
    "flying",
    "position",
    "look",
    "position_look",
    "player_input",
];

/// `LpVec3` round trip of a velocity in blocks per tick (what the motion packet delivers).
pub fn lpvec3(v: [f64; 3]) -> [f64; 3] {
    let sanitize = |x: f64| {
        if x.is_nan() {
            0.0
        } else {
            x.clamp(-1.717_986_918_3e10, 1.717_986_918_3e10)
        }
    };
    let (x, y, z) = (sanitize(v[0]), sanitize(v[1]), sanitize(v[2]));
    let cl = x.abs().max(y.abs()).max(z.abs());
    if cl < 3.051_944_088_384_301e-5 {
        return [0.0; 3];
    }
    let scale = cl.ceil() as i64;
    let pack = |c: f64| ((c * 0.5 + 0.5) * 32766.0).round_ties_even_java();
    let unpack = |p: i64| (((p & 32767) as f64).min(32766.0)) * 2.0 / 32766.0 - 1.0;
    let s = scale as f64;
    let (xn, yn, zn) = (pack(x / s), pack(y / s), pack(z / s));
    [unpack(xn) * s, unpack(yn) * s, unpack(zn) * s]
}

trait JavaRound {
    fn round_ties_even_java(self) -> i64;
}

impl JavaRound for f64 {
    /// `Math.round(double)`: the exact `floor(x + 1/2)`.
    fn round_ties_even_java(self) -> i64 {
        let f = self.floor();
        if self - f >= 0.5 {
            f as i64 + 1
        } else {
            f as i64
        }
    }
}

/// The use-key model of the harness (`Minecraft.handleKeybinds` with the crosshair on nothing and
/// a shield in the main hand).
#[derive(Default)]
struct UseKey {
    down: bool,
    clicks: u32,
    delay: i32,
    using: bool,
    /// Player ticks the current use has lasted.
    held: u32,
}

impl UseKey {
    /// Returns how long the use lasted when the key released it this tick.
    fn tick(&mut self, down: bool, can_use: bool) -> Option<u32> {
        if down && !self.down {
            self.clicks += 1;
        }
        self.down = down;
        if self.delay > 0 {
            self.delay -= 1;
        }
        let mut released = None;
        if self.using {
            if !down {
                self.using = false;
                released = Some(self.held);
            }
            self.clicks = 0;
        } else {
            while self.clicks > 0 {
                self.clicks -= 1;
                self.start(can_use);
            }
        }
        if down && self.delay == 0 && !self.using {
            self.start(can_use);
        }
        released
    }

    fn start(&mut self, can_use: bool) {
        self.delay = 4;
        if can_use {
            self.using = true;
            self.held = 0;
        }
    }
}

pub fn aabb_of(v: &Value) -> ghast_physics::math::Aabb {
    ghast_physics::math::Aabb::new(
        f64_of(&v[0]),
        f64_of(&v[1]),
        f64_of(&v[2]),
        f64_of(&v[3]),
        f64_of(&v[4]),
        f64_of(&v[5]),
    )
}

/// Replays one 26.1 case.
pub fn replay(case: &Case) -> Result<usize, Mismatch> {
    replay_with::<V26_1>(case)
}

/// [`replay`] with another rule set over the 26.1 block data (family checks).
/// What an entity that ticks after the player does to it.
enum AfterTick {
    /// Its crowding push.
    Push(modern::Pusher),
    /// Its shell opened (a shulker).
    Open(modern::ShulkerOpening),
}

pub fn replay_with<R: Row>(case: &Case) -> Result<usize, Mismatch> {
    let name = case.header["name"].as_str().unwrap_or("?").to_string();
    let mut world = world_of::<R>(&case.header);
    let moving_border = case.header["setup"]
        .get("ext")
        .and_then(|e| e.get("border"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut border = modern::BorderState::new();
    let t0 = &case.ticks[0];
    let mut p = player_of(&case.header, t0);
    let mut x = ext_of(&case.header, t0);
    if case.header["setup"]
        .get("ext")
        .and_then(|e| e.get("dimension"))
        .and_then(Value::as_str)
        == Some("the_nether")
    {
        p.level = modern::LevelInfo {
            min_y: 0,
            height: 256,
            fast_lava: true,
        };
    }
    let mm = |tick: i64, (field, expected, actual): (String, String, String)| Mismatch {
        case: name.clone(),
        tick,
        field,
        expected,
        actual,
    };
    if let Some(d) = diff(
        "state",
        &t0["state"],
        &state_json_ext::<R>(&p, &x, &world, false),
    ) {
        return Err(mm(0, d));
    }
    // A hand item without a use duration (a firework rocket) is never "in use".
    let ext = case.header["setup"].get("ext");
    let hand = ext.and_then(|e| e.get("hand")).and_then(Value::as_str);
    let durable_use = hand.is_none() || hand == Some("trident");
    let riptide = ext.and_then(|e| e.get("riptide")).map_or(0, i);
    let raining = ext
        .and_then(|e| e.get("raining"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // The riptide enchantment's trident_spin_attack_strength: 1.5 + 0.75 per level above I.
    let strength = 1.5f32 + 0.75 * (riptide - 1) as f32;
    let has_item = durable_use
        && case.ticks.iter().any(|t| {
            t["input"]["keys"]
                .as_str()
                .is_some_and(|k| k.split(',').any(|n| n == "use"))
        });
    let mut use_key = UseKey::default();
    let delayed = case.header["setup"]["delayed_load"]
        .as_bool()
        .unwrap_or(false);
    let mut gate = if delayed {
        modern::LoadGate::waiting()
    } else {
        modern::LoadGate::loaded()
    };
    if case.header["setup"]
        .get("health")
        .is_some_and(|h| f32_of(h) <= 0.0)
    {
        gate.player_alive(false);
    }
    let mut compiled = false;
    let mut out = Packets::new();
    // Scoreboard teams (`set_player_team` events) for the push rules.
    let mut teams = super::Teams::default();
    // Entities spawned (setup and events): id -> (type, position, yaw); the boat the player rides.
    let mut spawned: std::collections::HashMap<i64, (String, [f64; 3], f32)> = Default::default();
    // The record whose tick is a spawned entity's first (setup: 1): a boat boarded later has
    // ticked (its status is taken) before.
    let mut first_tick: std::collections::HashMap<i64, i64> = Default::default();
    if let Some(list) = ext
        .and_then(|e| e.get("entities"))
        .and_then(Value::as_array)
    {
        for e in list {
            spawned.insert(
                e["id"].as_i64().unwrap(),
                (
                    e["entity"].as_str().unwrap().to_string(),
                    f3(&e["pos"]),
                    f32_of(&e["yaw"]),
                ),
            );
        }
    }
    // Shulker shells: id -> (position, attach face, peek byte, peek amount, scale).
    let mut shells: std::collections::HashMap<i64, ([f64; 3], u8, i8, f32, f32)> =
        Default::default();
    let new_shell = |pos: [f64; 3]| {
        let f = |v: f64| v.floor();
        (
            [f(pos[0]) + 0.5, f(pos[1] + 0.5), f(pos[2]) + 0.5],
            0u8,
            0i8,
            0.0f32,
            1.0f32,
        )
    };
    let mut riding: Option<(i64, String, modern::Boat)> = None;
    // Living mounts (spawned ones of a modelled type) and the one the player rides.
    let mut mounts: std::collections::BTreeMap<i64, (String, modern::Mount)> = Default::default();
    let mut mounted: Option<i64> = None;
    // The player's main and off hand items (`hand` events, off hand equipment).
    let mut hands: (Option<String>, Option<String>) = (None, None);
    // The level's game time once the server set it (it then ticks after every tick).
    let mut game_time: Option<i64> = None;
    for (id, (ty, pos, yaw)) in &spawned {
        if let Some(k) = modern::MountKind::from_entity_name(ty) {
            mounts.insert(
                *id,
                (
                    ty.clone(),
                    modern::Mount::new(k, *pos, angle_byte(*yaw), 0.0),
                ),
            );
        }
    }
    // A vehicle the server moves (a minecart): its id; its position comes from the record.
    let mut seat: Option<i64> = None;
    let mut teleport_id = 0i64;
    // The ridden vehicle interpolated in the last tick (the tracker's state, from the record), and
    // the last recorded positions of the other entities (the tracker's, for unridden mounts).
    let mut vehicle_interp = false;
    let mut moved_at: std::collections::HashMap<i64, i64> = Default::default();
    // The passengers of each vehicle (set_passengers): a boat does not collide with its own.
    let mut aboard: std::collections::HashMap<i64, Vec<i64>> = Default::default();
    for rec in &case.ticks[1..] {
        let t = rec["t"].as_i64().unwrap();
        let input = &rec["input"];
        out.clear();
        // Entities the server moved this tick (teleport-entity events).
        let mut moved: Vec<i64> = Vec::new();
        let mut sent: Vec<Value> = Vec::new();
        // A tick without mouse turn: the look stays where the packets left it.
        let mut no_turn = false;
        if let Some(events) = input.get("events").and_then(Value::as_array) {
            for e in events {
                match e["type"].as_str().unwrap() {
                    "no_turn" => no_turn = true,
                    "velocity" => {
                        let v = [
                            f64::from(i(&e["x"])) / 8000.0,
                            f64::from(i(&e["y"])) / 8000.0,
                            f64::from(i(&e["z"])) / 8000.0,
                        ];
                        p.apply_velocity(lpvec3(v));
                    }
                    "explosion" => {
                        // handleExplosion: the knockback (plain doubles) added to the delta movement,
                        // as ghast-client's sim applies it.
                        let k = f3(&e["knockback"]);
                        if R::EXPLOSION_MOTION_PACKET {
                            // 26.4: an `add_entity_motion` packet (LpVec3) before the explosion.
                            p.add_entity_motion(lpvec3(k));
                        } else {
                            p.apply_velocity([p.vel[0] + k[0], p.vel[1] + k[1], p.vel[2] + k[2]]);
                        }
                    }
                    "teleport" => {
                        let flags = e.get("flags").and_then(Value::as_u64).unwrap_or(0) as u32;
                        let delta = e.get("delta").map_or([0.0; 3], f3);
                        let reply = p.apply_teleport_in::<R>(
                            f3(&e["pos"]),
                            delta,
                            f32_of(&e["yaw"]),
                            f32_of(&e["pitch"]),
                            flags,
                        );
                        if R::TELEPORT_CONFIRM_POSE {
                            // 26.3: one confirm carrying the pose the player took.
                            teleport_id += 1;
                            let mut c = packet_json(&reply);
                            c["name"] = json!("teleport_confirm");
                            c["teleport_id"] = json!(teleport_id);
                            if let Some(o) = c.as_object_mut() {
                                o.remove("on_ground");
                                o.remove("horizontal_collision");
                            }
                            sent.push(c);
                        } else {
                            sent.push(packet_json(&reply));
                        }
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
                        let mods: Vec<(ModifierId, f64, u8)> = e["modifiers"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|m| {
                                (
                                    modifier_id(m[0].as_str().unwrap()),
                                    f64_of(&m[1]),
                                    i(&m[2]) as u8,
                                )
                            })
                            .collect();
                        p.apply_attribute(AttributeKind::MovementSpeed, f64_of(&e["base"]), &mods);
                    }
                    "attribute" => {
                        let name = e["attribute"].as_str().unwrap();
                        let mods: Vec<(ModifierId, f64, u8)> = e["modifiers"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|m| {
                                (
                                    ModifierId::new(m[0].as_str().unwrap()),
                                    f64_of(&m[1]),
                                    i(&m[2]) as u8,
                                )
                            })
                            .collect();
                        if let Some(kind) = AttributeKind::from_name(name) {
                            p.apply_attribute(kind, f64_of(&e["base"]), &mods);
                        } else {
                            x.attributes
                                .get_mut(name)
                                .expect("movement attribute")
                                .apply_packet(f64_of(&e["base"]), &mods);
                        }
                    }
                    "level_chunks_load_start" => gate.level_chunks_load_start(),
                    "section_compiled" => compiled = b(&e["compiled"]),
                    "load_timeout" => gate.time_out(),
                    "shared_flags" => {
                        let cur = x.shared_flags(&p);
                        let next = (cur & !(i(&e["clear"]) as u8)) | i(&e["set"]) as u8;
                        x.apply_shared_flags(&mut p, next);
                    }
                    "equipment" if e["slot"] == "offhand" => {
                        hands.1 = e["item"].as_str().map(str::to_string);
                    }
                    "equipment" => {
                        assert_eq!(e["slot"], "chest");
                        x.glider = glider(e.get("item"), e.get("damage"));
                    }
                    "living_flags" => {
                        let cur = x.living_flags();
                        let next = (cur & !(i(&e["clear"]) as u8)) | i(&e["set"]) as u8;
                        x.apply_living_flags(next);
                    }
                    "firework" => {
                        assert!(x.attach_rocket(i(&e["id"]), p.pos));
                    }
                    "remove_entity" => x.remove_rocket(i(&e["id"])),
                    // Other entities: their boxes come with the tick record.
                    "spawn" => {
                        let (id, ty) = (e["id"].as_i64().unwrap(), e["entity"].as_str().unwrap());
                        if let Some(k) = modern::MountKind::from_entity_name(ty) {
                            let mt = modern::Mount::new(
                                k,
                                f3(&e["pos"]),
                                angle_byte(f32_of(&e["yaw"])),
                                0.0,
                            );
                            mounts.insert(id, (ty.to_string(), mt));
                        }
                        spawned.insert(id, (ty.to_string(), f3(&e["pos"]), f32_of(&e["yaw"])));
                        first_tick.insert(id, t);
                    }
                    "team" => teams.apply(e),
                    "entity_equipment" => {
                        if e["slot"] == "saddle"
                            && let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap())
                        {
                            mt.set_saddled(e["item"].as_str() == Some("saddle"));
                        }
                        // A happy ghast's harness (body slot).
                        if e["slot"] == "body"
                            && let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap())
                            && mt.kind() == modern::MountKind::HappyGhast
                        {
                            mt.set_saddled(
                                e["item"].as_str().is_some_and(|i| i.ends_with("_harness")),
                            );
                        }
                    }
                    // A nautilus: tame bit, the server's dash flag.
                    "tame_flags" => {
                        if let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap()) {
                            mt.set_horse_flags(i(&e["flags"]) as u8);
                        }
                    }
                    "dash" => {
                        if let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap()) {
                            mt.set_dash(b(&e["dash"]));
                        }
                    }
                    "stays_still" => {
                        if let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap()) {
                            mt.set_stays_still(b(&e["still"]));
                        }
                    }
                    "horse_flags" => {
                        if let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap()) {
                            mt.set_horse_flags(i(&e["flags"]) as u8);
                        }
                    }
                    "shulker_data" => {
                        let id = e["id"].as_i64().unwrap();
                        let pos = spawned.get(&id).expect("spawned shulker").1;
                        let s = shells.entry(id).or_insert_with(|| new_shell(pos));
                        if i(&e["face"]) >= 0 {
                            s.1 = i(&e["face"]) as u8;
                        }
                        if i(&e["peek"]) >= 0 {
                            s.2 = i(&e["peek"]) as i8;
                        }
                    }
                    "entity_attribute"
                        if e["attribute"]
                            .as_str()
                            .is_some_and(|a| a.ends_with("scale"))
                            && spawned
                                .get(&e["id"].as_i64().unwrap())
                                .is_some_and(|s| s.0 == "shulker") =>
                    {
                        // Shulker.sanitizeScale: the attribute (0.0625 ..= 16), at most 3.
                        let id = e["id"].as_i64().unwrap();
                        let pos = spawned[&id].1;
                        let s = shells.entry(id).or_insert_with(|| new_shell(pos));
                        s.4 = (f64_of(&e["base"]).clamp(0.0625, 16.0) as f32).min(3.0);
                    }
                    "entity_attribute" => {
                        if let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap()) {
                            mt.apply_attribute(
                                e["attribute"].as_str().unwrap(),
                                f64_of(&e["base"]),
                                &[],
                            );
                        }
                    }
                    "hand" => hands.0 = e["item"].as_str().map(str::to_string),
                    "game_time" => {
                        let t = e["time"].as_i64().unwrap();
                        game_time = Some(t);
                        for (_, mt) in mounts.values_mut() {
                            mt.set_game_time(t);
                        }
                    }
                    "camel_pose" => {
                        if let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap()) {
                            mt.set_camel_sitting(b(&e["sitting"]));
                            mt.set_last_pose_change_tick(e["tick"].as_i64().unwrap());
                        }
                    }
                    "camel_dash" => {
                        if let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap()) {
                            mt.set_dashing(b(&e["on"]));
                        }
                    }
                    "boost" => {
                        if let Some((_, mt)) = mounts.get_mut(&e["id"].as_i64().unwrap()) {
                            mt.set_boost_time_in::<R>(i(&e["total"]));
                        }
                    }
                    "entity_move" => {
                        // A teleport sets the motion (its delta: zero here) and the ground flag;
                        // the position is the tracker's interpolation (from the record).
                        let id = e["id"].as_i64().unwrap();
                        moved.push(id);
                        if let Some((_, mt)) = mounts.get_mut(&id) {
                            mt.server_teleport([0.0; 3], b(&e["on_ground"]));
                            let to = f3(&e["pos"]);
                            let d: f64 = (0..3).map(|k| (to[k] - mt.pos()[k]).powi(2)).sum();
                            if d > 4096.0 {
                                mt.server_snap(to, f32_of(&e["yaw"]), 0.0);
                                if mounted == Some(id) {
                                    mt.position_passenger_in::<R>(&mut p);
                                }
                            }
                        }
                        if let Some((_, _, bt)) = riding.as_mut().filter(|r| r.0 == id) {
                            bt.server_teleport([0.0; 3], b(&e["on_ground"]));
                            // Too far to interpolate: there at once.
                            let to = f3(&e["pos"]);
                            let d: f64 = (0..3).map(|k| (to[k] - bt.pos()[k]).powi(2)).sum();
                            if d > 4096.0 {
                                bt.server_snap(to, f32_of(&e["yaw"]), 0.0);
                                bt.position_passenger_in::<R>(&mut p);
                            }
                        }
                    }
                    "ride" => {
                        let vehicle = e["vehicle"].as_i64().unwrap();
                        let on = e["passengers"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|v| v.as_i64() == Some(1));
                        let is_boat = spawned
                            .get(&vehicle)
                            .is_some_and(|s| modern::BoatKind::from_entity_name(&s.0).is_some());
                        let list = e["passengers"].as_array().unwrap();
                        let index = list.iter().position(|v| v.as_i64() == Some(1));
                        aboard.insert(vehicle, list.iter().filter_map(Value::as_i64).collect());
                        if let Some((_, mt)) = mounts.get_mut(&vehicle) {
                            if let Some(k) = index {
                                mt.set_seat(k);
                            }
                            mt.set_passenger_count(list.len());
                            if on && mounted != Some(vehicle) {
                                mt.board(&mut p);
                                mounted = Some(vehicle);
                                // AbstractHorse.addPassenger: the view of a horse-family mount
                                // the client has not turned since its spawn (yHeadRotO = the
                                // spawn's head yaw, xRotO = 0).
                                use modern::MountKind as K;
                                if matches!(
                                    mt.kind(),
                                    K::Horse
                                        | K::Donkey
                                        | K::Mule
                                        | K::SkeletonHorse
                                        | K::ZombieHorse
                                        | K::Camel
                                        | K::CamelHusk
                                ) {
                                    p.yaw = angle_byte(spawned[&vehicle].2) % 360.0;
                                    p.pitch = 0.0;
                                }
                            } else if !on && mounted == Some(vehicle) {
                                modern::Mount::dismount(&mut x);
                                mounted = None;
                            }
                        } else if !is_boat {
                            if on && seat != Some(vehicle) {
                                modern::Seat::board(&mut p);
                                seat = Some(vehicle);
                            } else if !on && seat == Some(vehicle) {
                                seat = None;
                            }
                        } else if on {
                            if riding.as_ref().is_none_or(|r| r.0 != vehicle) {
                                let (ty, pos, yaw) = spawned[&vehicle].clone();
                                let kind = modern::BoatKind::from_entity_name(&ty).unwrap();
                                let mut bt = modern::Boat::new(kind, pos, angle_byte(yaw), 0.0);
                                if t > first_tick.get(&vehicle).copied().unwrap_or(1) {
                                    bt.set_watched_status::<R, _>(&world);
                                }
                                bt.board(&mut p);
                                riding = Some((vehicle, ty, bt));
                            }
                            if let (Some((_, _, bt)), Some(k)) = (riding.as_mut(), index) {
                                bt.set_passengers(k, list.len());
                                // The other passengers here are armor stands.
                                bt.set_front_not_player(list[0].as_i64() != Some(1));
                            }
                        } else if riding.as_ref().is_some_and(|r| r.0 == vehicle) {
                            riding = None;
                        }
                    }
                    "vehicle_move" => {
                        if let Some((_, mt)) = mounted.and_then(|id| mounts.get_mut(&id)) {
                            if let Some(reply) = mt.server_move(
                                f3(&e["pos"]),
                                f32_of(&e["yaw"]),
                                f32_of(&e["pitch"]),
                            ) {
                                sent.push(packet_json(&reply));
                            }
                        } else if let Some((_, _, bt)) = riding.as_mut() {
                            let reply = bt.server_move(
                                f3(&e["pos"]),
                                f32_of(&e["yaw"]),
                                f32_of(&e["pitch"]),
                            );
                            sent.push(packet_json(&reply));
                        }
                    }
                    // 26.3: the server's bubble column event for the boat the player controls.
                    "entity_event" => {
                        let ev = e["event"].as_i64().unwrap();
                        if let Some((_, _, bt)) =
                            riding.as_mut().filter(|r| Some(r.0) == e["id"].as_i64())
                            && (ev == 71 || ev == 72)
                        {
                            bt.bubble_column_event(ev == 71);
                        }
                    }
                    // A block the server changed (26.4 brittle ice breaking under the player).
                    "block_change" => {
                        let pos: Vec<i32> = e["pos"].as_array().unwrap().iter().map(i).collect();
                        world.set_raw(pos[0], pos[1], pos[2], i(&e["raw"]) as u16);
                    }
                    "border_center" => border.set_center(f64_of(&e["x"]), f64_of(&e["z"])),
                    "border_size" => border.set_size(f64_of(&e["size"])),
                    "border_lerp" => border.lerp_size(
                        f64_of(&e["from"]),
                        f64_of(&e["to"]),
                        e["ticks"].as_i64().unwrap(),
                    ),
                    other => panic!("unknown event {other}"),
                }
            }
        }
        if moving_border {
            world.set_border(border.collision_border());
        }
        let (keys, use_down) = keys_of(input["keys"].as_str().unwrap());
        // Mouse turning happens before the key handling: a release launches along the new look.
        let (yaw, pitch) = if no_turn {
            (p.yaw, p.pitch)
        } else {
            (f32_of(&input["yaw"]), f32_of(&input["pitch"]))
        };
        let (old_yaw, old_pitch) = (p.yaw, p.pitch);
        if riptide > 0 {
            p.yaw = yaw;
            p.pitch = pitch;
        }
        let wet = modern::in_water_or_rain::<R, _>(&p, &world, raining);
        let can_use = has_item && !p.spectator && (riptide == 0 || wet);
        if let Some(held) = use_key.tick(use_down, can_use)
            && riptide > 0
            && held >= 10
            && wet
        {
            // At the key handling, before any entity ticks: the collidable entities' boxes from
            // before the tick stop the ground launch's move up.
            let launch: Vec<ghast_physics::math::Aabb> = rec
                .get("entities")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|e| {
                    e.get("player").is_none()
                        && e["id"].as_i64() != riding.as_ref().map(|r| r.0).or(mounted).or(seat)
                        && e["type"].as_str().is_some_and(modern::collides_26_1)
                        && b(&e["alive"])
                })
                .filter_map(|e| e.get("pre").map(aabb_of))
                .collect();
            let around = modern::Surroundings::new().with_entities(&launch);
            modern::riptide_in::<R, _>(&mut p, &mut x, &around, &world, strength);
        }
        if riptide > 0 && !gate.is_loaded() {
            p.yaw = old_yaw;
            p.pitch = old_pitch;
        }
        let ti = TickInput {
            keys,
            yaw,
            pitch,
            using_item: use_key.using,
        };
        // Other entities in the client's tick order: those before the player push it first (with
        // their box after their tick); the player collides with the collidable ones as they are
        // when it ticks; those after it push it after its tick.
        let ents = rec.get("entities").and_then(Value::as_array);
        let mut colliders: Vec<(i64, ghast_physics::math::Aabb)> = Vec::new();
        let mut after: Vec<AfterTick> = Vec::new();
        let vehicle_id = riding.as_ref().map(|r| r.0).or(mounted).or(seat);
        let mut boat_colliders: Vec<(i64, ghast_physics::math::Aabb)> = Vec::new();
        let mut others: Vec<modern::OtherEntity> = Vec::new();
        if let Some(ents) = ents {
            let mut before_player = true;
            for e in ents {
                // A passenger ticks with its vehicle.
                let here = match vehicle_id {
                    Some(v) => e["id"].as_i64() == Some(v),
                    None => e.get("player").is_some(),
                };
                if here {
                    before_player = false;
                }
                if e.get("player").is_some() || e["id"].as_i64() == vehicle_id {
                    continue;
                }
                let name = e["type"].as_str().unwrap();
                let living = ghast_data::v26_1::entity_by_name(name)
                    .and_then(|i| ghast_data::v26_1::entity_type(i.id))
                    .is_some_and(|t| t.is_living());
                let post = e.get("post").map(aabb_of);
                let pre = e.get("pre").map(aabb_of);
                let at_tick = if before_player { post } else { pre };
                let order = e
                    .get("query_order")
                    .and_then(Value::as_i64)
                    .unwrap_or(i64::MAX);
                // The riptide spin's contacts: every entity still in the level.
                if let Some(bb) = at_tick {
                    others.push(modern::OtherEntity::new(bb, living));
                }
                if modern::collides_26_1(name)
                    && b(&e["alive"])
                    && let Some(bb) = at_tick
                {
                    colliders.push((order, bb));
                }
                // A happy ghast the player does not ride: kept still, or the player on top.
                if name == "happy_ghast"
                    && b(&e["alive"])
                    && let Some(bb) = at_tick
                    && let Some((_, g)) = e["id"].as_i64().and_then(|id| mounts.get(&id))
                    && modern::happy_ghast_collides(g.stays_still(), &bb, p.pos[1])
                {
                    colliders.push((order, bb));
                }
                // A boat collides with collidable and pushable entities (canVehicleCollide).
                let same_vehicle = vehicle_id
                    .and_then(|v| aboard.get(&v))
                    .is_some_and(|l| e["id"].as_i64().is_some_and(|id| l.contains(&id)));
                if vehicle_id.is_some()
                    && !same_vehicle
                    && (modern::collides_26_1(name)
                        || modern::push_kind_26_1(name, living).is_some())
                    && b(&e["alive"])
                    && let Some(bb) = at_tick
                {
                    boat_colliders.push((order, bb));
                }
                // Team collision rules (`EntitySelector.pushableBy`): the pusher's team and ours.
                let allowed = e["id"].as_i64().is_none_or(|id| {
                    teams.may_push(&super::modern_score_name(id), super::ORACLE_NAME)
                });
                // A shulker pushes with its box from before its tick (`pushEntities` comes before
                // `onPeekAmountChange` rebuilds the box with the new opening).
                // GHAST_SHULKER_BEFORE: replay as before opening shulkers were modelled.
                let before_model = std::env::var_os("GHAST_SHULKER_BEFORE").is_some();
                let push_box = if name == "shulker" && !before_model {
                    pre.or(post)
                } else {
                    post
                };
                if let (Some(kind), Some(bb), true) =
                    (modern::push_kind_26_1(name, living), push_box, allowed)
                {
                    let pusher = modern::Pusher::new(f3(&e["pos"]), bb, kind);
                    if before_player {
                        modern::push_by::<R, _>(&mut p, &x, &world, &pusher);
                    } else {
                        after.push(AfterTick::Push(pusher));
                    }
                }
                // A shulker's shell eases 0.05 a tick towards its peek; an opening one moves the
                // player in the part of its box it grew into (end of its tick).
                if name == "shulker"
                    && !before_model
                    && let Some(id) = e["id"].as_i64()
                    && let Some(sp) = spawned.get(&id)
                {
                    let s = shells.entry(id).or_insert_with(|| new_shell(sp.1));
                    let old = s.3;
                    let target = f32::from(s.2) * 0.01;
                    if old != target {
                        let clamp = |v: f32, lo: f32, hi: f32| if v < lo { lo } else { v.min(hi) };
                        s.3 = if old > target {
                            clamp(old - 0.05, target, 1.0)
                        } else {
                            clamp(old + 0.05, 0.0, target)
                        };
                        let o = modern::ShulkerOpening::new(s.0, s.4, s.1, old, s.3);
                        if before_player {
                            let around = modern::Surroundings::new();
                            modern::push_by_opening_shulker::<R, _>(
                                &mut p, &mut x, &around, &world, &o,
                            );
                        } else {
                            after.push(AfterTick::Open(o));
                        }
                    }
                }
            }
        }
        // In the level's getEntities order (sections, then the order entities entered them).
        colliders.sort_by_key(|c| c.0);
        let colliders: Vec<ghast_physics::math::Aabb> =
            colliders.into_iter().map(|c| c.1).collect();
        let around = modern::Surroundings::new()
            .with_entities(&colliders)
            .with_others(&others);
        // A ridden vehicle nobody on this client steers: where the tracker has it after this tick's
        // interpolation step (the record), and whether it interpolates (an active interpolation
        // last tick, or a teleport now). A steered one that still interpolates is not modelled.
        let interp_now = vehicle_interp || vehicle_id.is_some_and(|v| moved.contains(&v));
        if let Some(v) = rec.get("vehicle").filter(|v| v.get("pos").is_some()) {
            let (pos, yaw, pitch) = (f3(&v["pos"]), f32_of(&v["yaw"]), f32_of(&v["pitch"]));
            let steered = match (mounted.and_then(|id| mounts.get_mut(&id)), riding.as_mut()) {
                (Some((_, mt)), _) => {
                    let holds =
                        |n: &str| hands.0.as_deref() == Some(n) || hands.1.as_deref() == Some(n);
                    mt.set_rider_sticks(
                        holds("carrot_on_a_stick"),
                        holds("warped_fungus_on_a_stick"),
                    );
                    let c = mt.controlled();
                    if !c {
                        let still = b(&v["interpolating"]);
                        mt.follow_tracker(pos, yaw, pitch, interp_now, still);
                    }
                    c
                }
                (None, Some((_, _, bt))) => {
                    let c = bt.controlled();
                    if !c {
                        bt.follow_tracker(pos, yaw, pitch);
                    }
                    c
                }
                _ => false,
            };
            if steered && interp_now {
                return Err(mm(
                    t,
                    (
                        "vehicle.interpolating".into(),
                        "a steered vehicle that interpolates".into(),
                        "not modelled".into(),
                    ),
                ));
            }
        }
        // Unridden mounts the server moved: the tracker's position (the record's).
        for (id, (_, mt)) in &mut mounts {
            if Some(*id) == mounted {
                continue;
            }
            let now = ents
                .into_iter()
                .flatten()
                .find(|e| e["id"].as_i64() == Some(*id))
                .and_then(|e| e.get("pos"));
            if moved.contains(id) {
                moved_at.insert(*id, t);
            }
            // Within its interpolation (three steps; the cases move it once in a while).
            if let Some(pos) = now
                && moved_at.get(id).is_some_and(|m| t - m < 4)
            {
                mt.follow_tracker(f3(pos), mt.yaw(), mt.pitch(), true, true);
            }
        }
        // 26.3 sends the movement packets after the level's entities: a shulker that opens into
        // the player after its tick moves it before they are sent.
        let deferred = R::SEND_AFTER_ENTITIES
            && mounted.is_none()
            && seat.is_none()
            && riding.is_none()
            && after.iter().any(|a| matches!(a, AfterTick::Open(_)));
        if let Some((_, mt)) = mounted.and_then(|id| mounts.get_mut(&id)) {
            let holds = |n: &str| hands.0.as_deref() == Some(n) || hands.1.as_deref() == Some(n);
            mt.set_rider_sticks(
                holds("carrot_on_a_stick"),
                holds("warped_fungus_on_a_stick"),
            );
            modern::tick_mount::<R, _>(
                mt, &mut p, &mut x, &around, &colliders, &ti, &world, &mut out,
            );
        } else if seat.is_some() {
            let s = modern::Seat::new(f3(&rec["vehicle"]["pos"]), modern::Seat::MINECART);
            modern::tick_passenger::<R, _>(&mut p, &mut x, &around, &s, &ti, &world, &mut out);
        } else if let Some((_, _, bt)) = riding.as_mut() {
            boat_colliders.sort_by_key(|c| c.0);
            let bc: Vec<ghast_physics::math::Aabb> = boat_colliders.iter().map(|c| c.1).collect();
            modern::tick_boat::<R, _>(bt, &mut p, &mut x, &around, &bc, &ti, &world, &mut out);
        } else if deferred {
            gate.step_in_deferred::<R, _>(&mut p, &mut x, &around, &ti, &world, compiled, &mut out);
        } else {
            gate.step_in::<R, _>(&mut p, &mut x, &around, &ti, &world, compiled, &mut out);
        }
        // Mounts nobody rides tick after the player (they slow down and are pushed off it).
        for (id, (_, mt)) in &mut mounts {
            if Some(*id) != mounted {
                mt.tick_alone::<R, _>(&world, &p, &x);
            }
        }
        if gate.is_loaded() {
            for a in &after {
                match a {
                    AfterTick::Push(pusher) => {
                        modern::push_by::<R, _>(&mut p, &x, &world, pusher);
                    }
                    AfterTick::Open(o) => {
                        // The other entities' boxes as the player's tick saw them.
                        let around = modern::Surroundings::new().with_entities(&colliders);
                        modern::push_by_opening_shulker::<R, _>(&mut p, &mut x, &around, &world, o);
                    }
                }
            }
            if deferred {
                modern::send_after_entities::<R>(&mut p, &mut out);
            }
        }
        if let Some(t) = &mut game_time {
            // ClientLevel.tick: the time after the entities.
            *t += 1;
            for (_, mt) in mounts.values_mut() {
                mt.set_game_time(*t);
            }
        }
        if use_key.using {
            use_key.held += 1;
        }
        if moving_border {
            border.tick();
        }
        if let Some(l) = rec.get("client_loaded")
            && l.as_bool() != Some(gate.is_loaded())
        {
            return Err(mm(
                t,
                (
                    "client_loaded".into(),
                    l.to_string(),
                    gate.is_loaded().to_string(),
                ),
            ));
        }
        sent.extend(out.as_slice().iter().map(packet_json));
        vehicle_interp = rec
            .get("vehicle")
            .and_then(|v| v.get("interpolating"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        match (rec.get("vehicle"), riding.as_ref()) {
            (Some(v), None) if mounted.is_some() => {
                let id = mounted.unwrap();
                let (ty, mt) = &mounts[&id];
                let mut actual = mount_json(id, ty, mt, &x);
                if !mt.controlled() {
                    // The tracker's interpolation state (fed from the record).
                    actual["interpolating"] = v["interpolating"].clone();
                }
                if let Some(d) = diff("vehicle", v, &actual) {
                    if std::env::var("BOAT_DEBUG").is_ok() {
                        eprintln!(
                            "{name} t{t}\n  exp {v}\n  act {}",
                            mount_json(id, ty, mt, &x)
                        );
                    }
                    return Err(mm(t, d));
                }
            }
            (Some(v), Some((id, ty, bt))) => {
                let mut actual = boat_json(*id, ty, bt);
                if !bt.controlled() {
                    actual["interpolating"] = v["interpolating"].clone();
                }
                if let Some(d) = diff("vehicle", v, &actual) {
                    if std::env::var("BOAT_DEBUG").is_ok() {
                        eprintln!("{name} t{t}\n  exp {v}\n  act {}", boat_json(*id, ty, bt));
                    }
                    return Err(mm(t, d));
                }
            }
            (None, None) => {}
            (Some(_), None) if seat.is_some() => {}
            (v, r) => {
                return Err(mm(
                    t,
                    (
                        "vehicle".into(),
                        format!("{v:?}"),
                        format!("riding {:?}", r.map(|r| r.0)),
                    ),
                ));
            }
        }
        if let Some(d) = diff(
            "state",
            &rec["state"],
            &state_json_ext::<R>(&p, &x, &world, use_key.using),
        ) {
            return Err(mm(t, d));
        }
        let expected: Vec<Value> = rec["packets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| {
                let n = p["name"].as_str().unwrap_or("");
                PACKETS_26.contains(&n) || (R::TELEPORT_CONFIRM_POSE && n == "teleport_confirm")
            })
            .cloned()
            .collect();
        if let Some(d) = diff("packets", &Value::Array(expected), &Value::Array(sent)) {
            return Err(mm(t, d));
        }
    }
    Ok(case.ticks.len() - 1)
}

/// Replays every case of a 26.1 file.
pub fn replay_file(path: &std::path::Path) -> super::Summary {
    replay_file_with::<V26_1>(path)
}

/// [`replay_file`] with another row.
pub fn replay_file_with<R: Row>(path: &std::path::Path) -> super::Summary {
    let mut s = super::Summary::default();
    for case in super::cases(path) {
        s.cases += 1;
        match replay_with::<R>(&case) {
            Ok(n) => s.ticks += n,
            Err(m) => s.failures.push(m),
        }
    }
    s
}
